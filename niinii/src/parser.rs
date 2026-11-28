use std::{collections::HashMap, sync::Arc};

use ichiran::prelude::*;
use thiserror::Error;

use crate::settings::Settings;

#[derive(Error, Debug)]
pub enum Error {
    #[error(transparent)]
    Ichiran(#[from] IchiranError),
    #[error(transparent)]
    RegexError(#[from] fancy_regex::Error),
}

#[derive(Debug)]
pub struct SyntaxTree {
    pub original_text: String,
    pub root: Root,
    /// Filled in asynchronously after the AST is displayable. May be empty
    /// while a kanji-info fetch is still in flight; callers must tolerate
    /// missing entries.
    pub kanji_info: HashMap<char, Kanji>,
    pub jmdict_data: JmDictData,
}
impl SyntaxTree {
    pub fn empty(&self) -> bool {
        self.root.is_flat()
    }
}

#[derive(Clone)]
pub struct Parser {
    shared: Arc<Shared>,
}
struct Shared {
    ichiran: Ichiran,
    _pg_daemon: Option<PostgresDaemon>,
}
impl Parser {
    /// Starts ichiran and its database. A parser whose database failed to
    /// start is still returned, with the reason, so the failure can be shown.
    pub async fn new(settings: &Settings) -> (Self, Option<Error>) {
        let ichiran = Ichiran::new(
            settings.ichiran.ichiran_path.path.clone(),
            settings.ichiran.ichiran_pool_size as usize,
        );
        let pg_daemon = async {
            let conn_params = ichiran.conn_params().await?;
            PostgresDaemon::start(
                &settings.ichiran.postgres_path.path,
                &settings.ichiran.db_path.path,
                conn_params,
            )
            .await
        }
        .await;
        let (pg_daemon, error) = match pg_daemon {
            Ok(pg_daemon) => (Some(pg_daemon), None),
            Err(err) => {
                tracing::error!(%err, "database did not start");
                (None, Some(err.into()))
            }
        };
        let parser = Self {
            shared: Arc::new(Shared {
                ichiran,
                _pg_daemon: pg_daemon,
            }),
        };
        (parser, error)
    }
    /// Parse the AST for display. Skips kanji info, which is fetched
    /// separately via `parse_kanji` and merged into the tree once it
    /// arrives. This is the latency-critical path: the AST renders as
    /// soon as romanize returns.
    pub async fn parse_ast(
        &self,
        text: &str,
        splits: &[(Split, String)],
        variants: u32,
    ) -> Result<SyntaxTree, Error> {
        let ichiran = &self.shared.ichiran;

        let (root, jmdict_data) =
            tokio::try_join!(ichiran.romanize(splits, variants), ichiran.jmdict_data(),)?;

        Ok(SyntaxTree {
            root,
            kanji_info: HashMap::new(),
            jmdict_data,
            original_text: text.to_string(),
        })
    }

    /// Fetch per-character kanji info for `text`. Runs concurrently with
    /// `parse_ast` and contends for the same ichiran-cli pool.
    pub async fn parse_kanji(&self, text: &str) -> Result<HashMap<char, Kanji>, Error> {
        Ok(self.shared.ichiran.kanji_from_str(text).await?)
    }

    /// Borrow of the underlying ichiran handle. Cloning it is cheap
    /// (`Ichiran` is `Arc`-backed) and safe to share across tasks.
    pub fn ichiran(&self) -> Ichiran {
        self.shared.ichiran.clone()
    }
}
