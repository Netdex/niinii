# niinii
[![image](https://i.imgur.com/9sDcn8v.png)](https://www.youtube.com/watch?v=Ap2jXEkhURM)

[Demonstration](https://www.youtube.com/watch?v=Ap2jXEkhURM)

niinii (knee-knee) is a graphical frontend for glossing and translating Japanese
text. Useful for assisted reading of text for language learning purposes. A
primary use case is glossing visual novels, which is shown in the demonstration
above. I made this tool with the express intent to read a single *specific*
visual novel, which is also where the name comes from. If someone else finds it
useful that's cool too.

For example, in the demonstration above, I use niinii along with a text hooker
to gloss the dialogue in a visual novel. The segmented phrase along with ruby
text (i.e. furigana) is displayed. Hovering over a segment will show dictionary
definitions and inflections from JMDict. You can pop open a separate window by
clicking on a segment. Hovering over kanji will show kanji information from
KANJIDIC2. Behold the LLM-based live translation. I would write a more detailed
user manual but I think you can probably figure it out.

Segmentation is implemented using
[Ichiran](https://github.com/tshatrov/ichiran) by
[tshatrov](https://github.com/tshatrov). Ichiran is pretty amazing at text 
segmentation compared to other tools I've tried.

niinii also translates lines with an LLM, through the OpenAI API or any
endpoint compatible with its Chat Completions API (e.g. a local llama.cpp
server). Since I started working on this project, the state of LLM-based
translation has drastically improved both in quality and latency. I won't
comment on the state of the art here since it changes on a monthly cadence.
Pick the visual novel you're reading from VNDB, and niinii teaches Ichiran its
character names and tells the translator who they are. Again, I would write a
more detailed user manual but you'll figure it out (Help > About niinii has a
few pointers). Bring your own API key.

## Why not use...
This is a tool created to service a personal need, and may not be useful to you.
Below, I laid out my personal justification for investing time into creating
this tool. If you agree, then this tool may be useful for you.

**Why not use MeCab, JParser, ChaSen, Jisho etc.?**: In my experience ichiran is
much better at segmentation, provides more metadata, and makes fewer mistakes.

**Why not use rikai(kun|chan), JGlossator?**: They don't do segmentation.

**Why not use DeepL, Google Translate, etc.?**: I want a gloss, not a
translation tool. ~~If I ever integrate translation features, I'd like to do so in
a way that supplements the gloss rather than dumping text.~~ I have finally
incorporated translation features into niinii. Of course, the purpose here is
still to supplement the gloss.

**Why not use the web frontend [ichi.moe](https://ichi.moe)?**: 
There are some features I'd like to experiment with to improve the glossing
experience.

## Build
Prepackaged builds are available in the
[Releases](https://github.com/Netdex/niinii/releases) section of this
repository: an installer (`-setup.exe`) and a portable `.7z`. These releases are seldom published and may be missing many unstable features. You may download bleeding-edge builds from [GitHub Actions](https://github.com/Netdex/niinii/actions).

The only target that is properly maintained is `x86_64-pc-windows-msvc`. There's
nothing stopping it from working on other targets (e.g. Linux), but additional
work may be required.

To build the application from source on Windows:
```bash
# install vcpkg
git clone https://github.com/microsoft/vcpkg
.\vcpkg\bootstrap-vcpkg.bat

# install freetype
vcpkg install freetype:x64-windows-static-md

git clone https://github.com/Netdex/niinii.git
cd niinii
cargo build --release
```

For Japanese language support, the following additional components are required:
- ichiran-cli ([Ichiran](https://github.com/tshatrov/ichiran))
- PostgreSQL installation with Ichiran database

Their locations are set in Options > Settings. The defaults point to `data/`,
where the prepackaged builds put them.

Given that the process of building these components for use with niinii is quite
involved, prebuilt versions are included with the prepackaged builds.
[docs/ichiran.md](docs/ichiran.md) describes how to build and pack them
yourself.

## Reporting issues
Run the application with tracing enabled, then create a GitHub issue with the log attached.
```pwsh
# powershell
$env:RUST_LOG="trace,hyper=off"
.\niinii.exe | Tee-Object -FilePath "niinii.log"
```

## Third-party
See NOTICE for a list of third-party software used in this project.
