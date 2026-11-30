//! VNDB integration runtime.
//!
//! Each user action (search, set-active, clear) spawns an HTTP fetch task
//! that updates `Arc<ArcSwap<VndbState>>` directly when it returns. Writes
//! are serialized through a small `update_lock` so concurrent fetches don't
//! lose updates; UI reads stay wait-free via `state.load()`.
//!
//! Stale fetches (e.g. user typed in the search box twice and the older
//! request finishes second) are filtered with a content check inside the
//! update closure: search compares the response's query against
//! `state.search_query`; active-VN fetches compare `summary.id` against
//! `state.active.summary.id`. The state itself is the source of truth for
//! "what does the user currently want", so no separate generation counter
//! is needed.
//!
//! When a VN is loaded, a pre-rendered system-prompt fragment is published
//! via `on_prompt_change`, and the character list is pushed into ichiran's
//! dictionary so the segmenter recognises proper nouns. Custom entries are
//! cleared on every transition (and once at startup, in case a prior run
//! crashed mid-injection).

use std::{
    collections::HashMap,
    fmt::Write as _,
    sync::{Arc, Mutex},
};

use arc_swap::ArcSwap;
use ichiran::prelude::*;
use tokio::task::JoinHandle;
use tracing::Instrument;
pub use vndb::{Character, SearchParams, SortKey, VnSummary};

use crate::gui::Rgba;

pub const VNDB_PROMPT_PREAMBLE: &str = "Use the following character list for names, genders and speakers. When the speaker needs to be inferred, try your best using the character information provided. If you are unsure of the speaker's gender, use neutral pronouns such as 'singular -they'.";

#[derive(Clone, Debug)]
pub struct ActiveVn {
    pub summary: VnSummary,
    pub characters: Vec<Character>,
    /// Pre-rendered system-prompt fragment, ready to attach to a translation.
    pub prompt: String,
}

#[derive(Clone, Debug, Default)]
pub struct VndbState {
    pub search_query: String,
    pub search_results: Vec<VnSummary>,
    pub searching: bool,
    pub loading_active: bool,
    pub active: Option<ActiveVn>,
    pub last_error: Option<Arc<str>>,
    /// Covers of the search results and the active VN, by URL: thumbnails,
    /// and full size once previewed.
    pub covers: HashMap<String, Cover>,
}

impl VndbState {
    pub fn cover(&self, vn: &VnSummary) -> Option<&Cover> {
        self.covers.get(&vn.image.as_ref()?.thumbnail)
    }

    pub fn full_cover(&self, vn: &VnSummary) -> Option<&Cover> {
        self.covers.get(&vn.image.as_ref()?.url)
    }
}

#[derive(Clone, Debug)]
pub enum Cover {
    Loading,
    Ready(Arc<Rgba>),
    Failed(Arc<str>),
}

#[derive(Clone)]
pub struct VndbHandle {
    inner: Arc<Inner>,
}

struct Inner {
    client: vndb::Client,
    ichiran: Ichiran,
    state: ArcSwap<VndbState>,
    /// Serialise read-modify-write on `state`. UI reads still go through
    /// `state.load()` lock-free.
    update_lock: Mutex<()>,
    /// At most one inject task in flight; each new task starts with a
    /// clear, so aborting the previous is safe.
    inject: Mutex<Option<JoinHandle<()>>>,
    on_prompt_change: Box<dyn Fn(Option<Arc<str>>) + Send + Sync>,
    /// Last prompt fragment we delivered, for content-based dedup.
    last_prompt: Mutex<Option<Arc<str>>>,
}

impl Inner {
    fn update<R>(&self, f: impl FnOnce(&mut VndbState) -> R) -> R {
        let _g = self.update_lock.lock().unwrap();
        let mut next = (**self.state.load()).clone();
        let r = f(&mut next);
        self.state.store(Arc::new(next));
        r
    }

    /// Recompute the active prompt fragment from `state` and fire the
    /// callback if it differs from the last one delivered.
    fn refresh_prompt(&self) {
        let now: Option<Arc<str>> = self
            .state
            .load()
            .active
            .as_ref()
            .filter(|a| !a.prompt.is_empty())
            .map(|a| Arc::from(a.prompt.as_str()));
        let mut last = self.last_prompt.lock().unwrap();
        let changed = match (&now, &*last) {
            (Some(a), Some(b)) => a.as_ref() != b.as_ref(),
            (None, None) => false,
            _ => true,
        };
        if changed {
            *last = now.clone();
            (self.on_prompt_change)(now);
        }
    }

    /// Starts downloading the covers at `urls` not already held, and lets go
    /// of those of VNs no longer shown.
    fn fetch_covers(self: &Arc<Self>, urls: Vec<String>) {
        let wanted = self.update(|s| {
            let shown: Vec<&str> = s
                .search_results
                .iter()
                .chain(s.active.as_ref().map(|a| &a.summary))
                .filter_map(|vn| vn.image.as_ref())
                .flat_map(|image| [image.thumbnail.as_str(), image.url.as_str()])
                .chain(urls.iter().map(String::as_str))
                .collect();
            s.covers.retain(|url, _| shown.contains(&url.as_str()));
            let mut wanted = Vec::new();
            for url in &urls {
                if !s.covers.contains_key(url) {
                    s.covers.insert(url.clone(), Cover::Loading);
                    wanted.push(url.clone());
                }
            }
            wanted
        });
        for url in wanted {
            let inner = Arc::clone(self);
            tokio::spawn(
                async move {
                    let cover = match inner.client.download(&url).await {
                        Ok(bytes) => tokio::task::spawn_blocking(move || decode(&bytes))
                            .await
                            .unwrap_or_else(|err| Err(err.to_string())),
                        Err(err) => Err(err.to_string()),
                    };
                    let cover = match cover {
                        Ok(rgba) => Cover::Ready(Arc::new(rgba)),
                        Err(err) => {
                            tracing::warn!(%url, %err, "vndb cover failed");
                            Cover::Failed(Arc::from(err))
                        }
                    };
                    // Unless let go of while downloading.
                    inner.update(|s| {
                        if let Some(slot) = s.covers.get_mut(&url) {
                            *slot = cover;
                        }
                    });
                }
                .instrument(tracing::Span::current()),
            );
        }
    }

    fn spawn_inject(&self, chars: Vec<Character>) {
        let mut slot = self.inject.lock().unwrap();
        if let Some(prev) = slot.take() {
            prev.abort();
        }
        let ichiran = self.ichiran.clone();
        *slot = Some(tokio::spawn(
            run_inject(ichiran, chars).instrument(tracing::Span::current()),
        ));
    }
}

pub fn spawn<F>(on_prompt_change: F, ichiran: Ichiran) -> VndbHandle
where
    F: Fn(Option<Arc<str>>) + Send + Sync + 'static,
{
    let inner = Arc::new(Inner {
        client: vndb::Client::new(),
        ichiran,
        state: ArcSwap::from_pointee(VndbState::default()),
        update_lock: Mutex::new(()),
        inject: Mutex::new(None),
        on_prompt_change: Box::new(on_prompt_change),
        last_prompt: Mutex::new(None),
    });
    // No eager cleanup. Every real action (`set_active`,
    // `set_active_by_id`, `clear_active`) starts its own inject job
    // with `clear_custom_entries` -- letting that one owner do the
    // work avoids racing the ichiran-cli pool's lazy init with an
    // abort, which can drop pool state mid-startup and leave the
    // user's first gloss looking up names that haven't been inserted.
    VndbHandle { inner }
}

impl VndbHandle {
    pub fn state(&self) -> Arc<VndbState> {
        self.inner.state.load_full()
    }

    pub fn search(&self, params: SearchParams) {
        let query = params.query.clone();
        self.inner.update(|s| {
            s.searching = true;
            s.search_query = query.clone();
        });
        let inner = self.inner.clone();
        tokio::spawn(
            async move {
                let result = inner.client.search_vn(&params).await;
                let landed = inner.update(|s| match result {
                    // Drop the response if the user has typed something
                    // else since this fetch was issued.
                    Ok(results) if s.search_query == query => {
                        s.search_results = results.clone();
                        s.searching = false;
                        Some(results)
                    }
                    Ok(_) => None,
                    Err(err) if s.search_query == query => {
                        tracing::error!(?err, "vndb search failed");
                        s.searching = false;
                        s.last_error = Some(Arc::from(err.to_string()));
                        None
                    }
                    Err(err) => {
                        tracing::debug!(?err, "vndb search (superseded)");
                        None
                    }
                });
                if let Some(results) = landed {
                    inner.fetch_covers(thumbnails(&results));
                }
            }
            .instrument(tracing::Span::current()),
        );
    }

    pub fn set_active(&self, summary: VnSummary) {
        self.inner
            .fetch_covers(thumbnails(std::slice::from_ref(&summary)));
        self.inner.update(|s| {
            s.loading_active = true;
            s.active = Some(ActiveVn {
                summary: summary.clone(),
                characters: Vec::new(),
                prompt: String::new(),
            });
        });
        let inner = self.inner.clone();
        tokio::spawn(
            async move { load_characters(inner, summary).await }
                .instrument(tracing::Span::current()),
        );
    }

    pub fn set_active_by_id(&self, id: String) {
        // Stake out the slot synchronously with a placeholder summary
        // so any racing set_active / clear_active sees us occupying
        // `state.active` and the id-based supersession check works.
        self.inner.update(|s| {
            s.loading_active = true;
            s.active = Some(ActiveVn {
                summary: placeholder_summary(&id),
                characters: Vec::new(),
                prompt: String::new(),
            });
        });
        let inner = self.inner.clone();
        tokio::spawn(
            async move {
                let summary = match inner.client.vn_by_id(&id).await {
                    Ok(Some(s)) => s,
                    Ok(None) => {
                        inner.update(|s| {
                            if active_id_is(s, &id) {
                                s.active = None;
                                s.loading_active = false;
                                s.last_error = Some(Arc::from(format!("vndb id {id} not found")));
                            }
                        });
                        return;
                    }
                    Err(err) => {
                        inner.update(|s| {
                            if active_id_is(s, &id) {
                                s.active = None;
                                s.loading_active = false;
                                s.last_error = Some(Arc::from(err.to_string()));
                            }
                        });
                        return;
                    }
                };
                // Bail before phase 2 if we've been superseded.
                if !active_id_is(&inner.state.load(), &id) {
                    return;
                }
                inner.fetch_covers(thumbnails(std::slice::from_ref(&summary)));
                load_characters(inner, summary).await;
            }
            .instrument(tracing::Span::current()),
        );
    }

    /// Starts downloading `vn`'s full-size cover, unless already held.
    pub fn preview(&self, vn: &VnSummary) {
        let Some(image) = &vn.image else { return };
        if !self.inner.state.load().covers.contains_key(&image.url) {
            self.inner.fetch_covers(vec![image.url.clone()]);
        }
    }

    pub fn clear_active(&self) {
        self.inner.update(|s| {
            s.active = None;
            s.loading_active = false;
        });
        self.inner.refresh_prompt();
        self.inner.spawn_inject(Vec::new());
    }
}

/// Stage two of `set_active` / `set_active_by_id`: fetch characters
/// for `summary` and apply, but only if the user hasn't superseded us.
async fn load_characters(inner: Arc<Inner>, summary: VnSummary) {
    let id = summary.id.clone();
    match inner.client.characters(&id).await {
        Ok(characters) => {
            let prompt = build_prompt(&summary, &characters);
            let chars_for_inject = characters.clone();
            let landed = inner.update(|s| {
                if !active_id_is(s, &id) {
                    return false;
                }
                s.active = Some(ActiveVn {
                    summary,
                    characters,
                    prompt,
                });
                s.loading_active = false;
                true
            });
            if landed {
                inner.refresh_prompt();
                inner.spawn_inject(chars_for_inject);
            }
        }
        Err(err) => {
            tracing::error!(?err, "vndb characters failed");
            let landed = inner.update(|s| {
                if !active_id_is(s, &id) {
                    return false;
                }
                s.active = None;
                s.loading_active = false;
                s.last_error = Some(Arc::from(err.to_string()));
                true
            });
            if landed {
                inner.refresh_prompt();
                inner.spawn_inject(Vec::new());
            }
        }
    }
}

fn thumbnails(vns: &[VnSummary]) -> Vec<String> {
    vns.iter()
        .filter_map(|vn| Some(vn.image.as_ref()?.thumbnail.clone()))
        .collect()
}

fn active_id_is(state: &VndbState, id: &str) -> bool {
    state.active.as_ref().map(|a| a.summary.id.as_str()) == Some(id)
}

/// Stub `VnSummary` we plant into `state.active` while a `set_active_by_id`
/// is in flight, before the real summary has arrived. Only the `id` matters
/// for the supersession check; the title is filler the UI may briefly show.
fn placeholder_summary(id: &str) -> VnSummary {
    VnSummary {
        id: id.to_string(),
        title: "...".to_string(),
        alttitle: None,
        released: None,
        length: None,
        rating: None,
        votecount: None,
        description: None,
        developers: Vec::new(),
        platforms: Vec::new(),
        image: None,
    }
}

fn decode(bytes: &[u8]) -> Result<Rgba, String> {
    let image = image::load_from_memory(bytes)
        .map_err(|err| err.to_string())?
        .into_rgba8();
    Ok(Rgba {
        width: image.width(),
        height: image.height(),
        pixels: image.into_raw(),
    })
}

/// Replace the set of injected character entries in the ichiran DB
/// with `characters` (empty `characters` just clears). Safe to abort
/// mid-flight: the supersedor's clear sweeps any partial rows.
async fn run_inject(ichiran: Ichiran, characters: Vec<Character>) {
    if let Err(err) = ichiran.clear_custom_entries().await {
        tracing::warn!(?err, "vndb: clear_custom_entries failed");
        return;
    }

    // Collect drafts, then group by (kanji, kana) so two characters
    // sharing a surname or given name produce a single dictionary
    // entry with both full names listed in the gloss (mirrors how
    // JMdict joins proper-noun glosses with `; `).
    let mut drafts: Vec<DraftEntry> = Vec::new();
    for ch in &characters {
        drafts.extend(build_entries(ch, &ichiran).await);
    }
    let entries = group_drafts(drafts);

    let mut injected = 0;
    for entry in &entries {
        if let Err(err) = ichiran.add_custom_entry(entry).await {
            tracing::warn!(?err, kanji = ?entry.kanji, kana = %entry.kana, "vndb: add_custom_entry failed");
            continue;
        }
        injected += 1;
    }
    tracing::info!(
        injected,
        characters = characters.len(),
        "vndb: name injection complete",
    );
}

/// One name token paired with the full character name it came from.
/// Multiple drafts with the same `(kanji, kana)` are merged into a
/// single [`CustomEntry`] by [`group_drafts`].
struct DraftEntry {
    kanji: Option<String>,
    kana: String,
    full_name: String,
}

fn group_drafts(drafts: Vec<DraftEntry>) -> Vec<CustomEntry> {
    let mut groups: Vec<(Option<String>, String, Vec<String>)> = Vec::new();
    for d in drafts {
        match groups
            .iter_mut()
            .find(|(k, n, _)| k == &d.kanji && n == &d.kana)
        {
            Some((_, _, names)) => {
                if !names.iter().any(|n| n == &d.full_name) {
                    names.push(d.full_name);
                }
            }
            None => groups.push((d.kanji, d.kana, vec![d.full_name])),
        }
    }
    groups
        .into_iter()
        .map(|(kanji, kana, names)| CustomEntry {
            kanji,
            kana,
            pos: "n-pr".to_string(),
            gloss: names.join("; "),
        })
        .collect()
}

/// Build [`DraftEntry`]s for one character. Multi-token names get one
/// draft per token *and* one for the full concatenated form, since
/// surnames and given names commonly appear on their own in dialogue
/// (with or without さん/くん/様 honorifics, which ichiran handles as
/// suffixes once the name itself is known).
///
/// Per-token pairing assumes `original` and `name` use the same word
/// order. VNDB doesn't strictly enforce that -- when a character has
/// Western-order romaji ("Kyousuke Saionji") against Eastern-order
/// kanji (西園寺 京介), the per-token readings will be swapped. The
/// kanji-text match still wires up segmentation correctly; only the
/// romaji rendering of the swapped tokens is wrong.
async fn build_entries(ch: &Character, ichiran: &Ichiran) -> Vec<DraftEntry> {
    let original = match ch.original.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => s,
        _ => return Vec::new(),
    };
    let original_tokens: Vec<&str> = original.split_whitespace().collect();
    let name_tokens: Vec<&str> = ch.name.split_whitespace().collect();

    let mut out = Vec::new();
    let push_entry = async |kanji_or_kana: &str, romaji: &str, out: &mut Vec<DraftEntry>| {
        if let Some(e) = make_draft(kanji_or_kana, romaji, &ch.name, ichiran).await {
            out.push(e);
        }
    };

    // Per-token: catches surname-only / given-name-only mentions, the
    // common case in dialogue.
    if original_tokens.len() > 1 && original_tokens.len() == name_tokens.len() {
        for (k, r) in original_tokens.iter().zip(name_tokens.iter()) {
            push_entry(k, r, &mut out).await;
        }
    }

    // Full concatenated form: catches the whole name appearing as one
    // chunk. (For single-token names this is the only entry emitted.)
    let full_kanji: String = original_tokens.concat();
    let full_romaji: String = name_tokens.concat();
    push_entry(&full_kanji, &full_romaji, &mut out).await;

    // Japanese aliases. VNDB returns aliases as flat strings with no
    // paired reading, so we can only inject the kana-only ones --
    // anything containing kanji has no derivable reading. Latin-script
    // aliases (English nicknames, translations) aren't useful for the
    // segmenter and are dropped.
    for alias in &ch.aliases {
        let alias = alias.trim();
        if alias.is_empty() {
            continue;
        }
        let chars: Vec<char> = alias.chars().collect();
        let has_kanji = chars.iter().any(is_kanji);
        let has_kana = chars.iter().any(|c| is_hiragana(c) || is_katakana(c));
        if has_kanji || !has_kana {
            continue;
        }
        if let Some(e) = make_draft(alias, "", &ch.name, ichiran).await {
            out.push(e);
        }
    }

    out
}

/// Build one [`DraftEntry`] for the given kanji-or-kana token and its
/// matching romaji. Returns `None` if the token is empty or the kana
/// reading can't be derived.
async fn make_draft(
    token: &str,
    romaji: &str,
    full_name: &str,
    ichiran: &Ichiran,
) -> Option<DraftEntry> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let has_kanji = token.chars().any(|c| is_kanji(&c));

    let (kanji, kana) = if !has_kanji {
        // Pure-kana token -- emit no <k_ele>, matching dict-custom's
        // `as-xml-simple` shape.
        (None, token.to_string())
    } else {
        let romaji = romaji.trim();
        if romaji.is_empty() {
            return None;
        }
        let kana = match ichiran.romaji_to_kana(romaji).await {
            Ok(k) if !k.trim().is_empty() => k.trim().to_string(),
            Ok(_) => return None,
            Err(err) => {
                tracing::debug!(?err, %romaji, "romaji_to_kana failed");
                return None;
            }
        };
        (Some(token.to_string()), kana)
    };

    Some(DraftEntry {
        kanji,
        kana,
        full_name: full_name.to_string(),
    })
}

fn build_prompt(summary: &VnSummary, characters: &[Character]) -> String {
    let mut out = String::new();
    out.push_str(VNDB_PROMPT_PREAMBLE);
    out.push_str("\n\nVisual novel: ");
    out.push_str(&summary.title);
    if let Some(alt) = &summary.alttitle {
        let _ = write!(out, " ({})", alt);
    }
    out.push_str("\n\nCharacters:\n");
    for ch in characters {
        out.push_str("- ");
        if let Some(orig) = &ch.original {
            out.push_str(orig);
            let _ = write!(out, " ({})", ch.name);
        } else {
            out.push_str(&ch.name);
        }
        if let Some(sex) = ch.sex {
            let _ = write!(out, " [{}]", sex.label());
        }
        if let Some(role) = ch.role_for(&summary.id) {
            let _ = write!(out, " [{}]", role);
        }
        let aliases: Vec<&str> = ch
            .aliases
            .iter()
            .map(|a| a.trim())
            .filter(|a| !a.is_empty())
            .collect();
        if !aliases.is_empty() {
            let _ = write!(out, " (aka: {})", aliases.join("; "));
        }
        out.push('\n');
    }
    out
}

/// A description's text without VNDB's markup or its spoilers. Brackets that
/// are not markup, such as a closing "[From Wikipedia]", are kept.
pub fn clean_description(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let at = &rest[open..];
        let Some(close) = at.find(']') else {
            rest = at;
            break;
        };
        let tag = at[1..close].to_ascii_lowercase();
        let after = &at[close + 1..];
        rest = match tag.as_str() {
            "b" | "/b" | "i" | "/i" | "u" | "/u" | "s" | "/s" | "quote" | "/quote" | "code"
            | "/code" | "/url" => after,
            _ if tag.starts_with("url=") => after,
            "spoiler" => split_at_close(after, "[/spoiler]").map_or("", |(_, rest)| rest),
            "raw" => {
                let (raw, rest) = split_at_close(after, "[/raw]").unwrap_or((after, ""));
                out.push_str(raw);
                rest
            }
            _ => {
                out.push('[');
                &at[1..]
            }
        };
    }
    out.push_str(rest);

    // At most one blank line in a row.
    let mut result = String::with_capacity(out.len());
    let mut blank = false;
    for line in out.lines() {
        let is_blank = line.trim().is_empty();
        if !(is_blank && blank) {
            result.push_str(line);
            result.push('\n');
        }
        blank = is_blank;
    }
    result.trim().to_string()
}

/// `s` split around the first `tag`, matched ignoring ASCII case.
fn split_at_close<'a>(s: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    let at = s.to_ascii_lowercase().find(tag)?;
    Some((&s[..at], &s[at + tag.len()..]))
}

#[cfg(test)]
mod tests {
    use super::clean_description;

    #[test]
    fn keeps_text_and_drops_markup() {
        let cases = [
            (
                "A [b]bold[/b] and [I]italic[/I] tale.",
                "A bold and italic tale.",
            ),
            (
                "Story.\n\n[From [url=https://en.wikipedia.org/wiki/X]Wikipedia[/url]]",
                "Story.\n\n[From Wikipedia]",
            ),
            ("Story.\n\n[From ErogeShop]", "Story.\n\n[From ErogeShop]"),
            ("Before [spoiler]twist[/SPOILER] after", "Before  after"),
            ("Cut [spoiler]to the end", "Cut"),
            ("[raw][b]as is[/b][/raw]", "[b]as is[/b]"),
            ("Ends [unclosed", "Ends [unclosed"),
            ("One\n\n\n\nTwo", "One\n\nTwo"),
        ];
        for (input, expected) in cases {
            assert_eq!(clean_description(input), expected, "{input:?}");
        }
    }
}
