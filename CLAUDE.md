# vswitcher

Our own application that cuts the cameras. It replaces OBS on the strih, the box that cuts the cameras (owner, 22.12.2026, zbynekdrlik/airuleset#1508). Until the takeover the `obs` project keeps the strih running.

## The code

A Rust workspace, version in the root `Cargo.toml` (`dev` must be above `main`).

| Crate | What |
|---|---|
| `vs-api` | The types of the API: state, commands, messages. The JSON is a promise to other projects; v1 only grows |
| `vs-core` | The mixing logic: `Switcher` takes commands and frame numbers. No clock, network or pictures. How the settings lie on the disk (`store.rs`), and beside them the table of each own LUT in a file of its own (`lut_files.rs`) |
| `vs-desk` | The owner of the mixing logic, shared by the simulator and the engine: serves the requests of the server, stores the settings. Never waits |
| `vs-gpu` | The pictures on the graphics card: cut and fade through Vulkan, and the same on the processor; a camera made larger when its picture comes (`Enlarger`: on the card, and on the processor when that does not get on); the views (multiview and the like) made of fields. Offers a view to other programs straight from the card (`Offer`), and packs what another program offers for NDI (`Packer`) |
| `vs-look` | How the views look: the places of the fields, names, frames, an empty field, the meter of the sound in the field of the program and a small one in that of the stream, and the panel that says whether vswitcher keeps up. Gives the layer that `vs-gpu` lays over the pictures, the meter and the panel as small ones of their own (`Patch`, three in a view at most) because they change by themselves, and the tools it is painted with. Reads the `.cube` file of an own LUT (`cube.rs`). Fonts: Barlow (OFL) |
| `vs-engine` | `vswitcher-engine`: each camera (JPEG XS or NDI, `--camera`), page and NDI source received and put on the genlock grid, the program mixed and sent as JPEG XS (with more than five JPEG XS cameras those that are seen only small are decoded in half of their size, `detail.rs`); then the views of that slot and the program for screens, on a thread of their own and only while somebody takes them. Other programs on the box take them as `vswitcher/program`, `vswitcher/multiview`, `vswitcher/crew`, `vswitcher/shading`, `vswitcher/hdmi-1` (what is chosen for that output) and `vswitcher/previews` (all cameras small and as they come, five times a second, for shading) under `/run/vstack/share` (vstack's `card-share`) |
| `vs-media` | `vswitcher-media`: the recordings of the program and of single cameras, and the outputs over NDI, in a process of its own. It learns from API v1 what to do and says there how it goes. It takes `vswitcher/take-program` over the card, `vswitcher/camera-<camera>` for the recording of a camera, which is without its scene, and `vswitcher/take-<source>` for NDI. For a file it takes every slot of them, encodes them there (`card-encode` of vstack, H.265) and writes Matroska with the sound of the program, which its own Dante device receives (`dlink` of dstack). Beside each file of the program it writes what was on air in it, by the states of API v1 (`lists.rs`): as JSON (`cuts.rs`) and as a timeline for editing (`timeline.rs`). When the box asks for it, old recordings are deleted to make room (`old.rs`). For NDI the card packs the newest one (`Packer` of `vs-gpu`), only while somebody takes the output; the views come from `vswitcher/<view>` |
| `vs-live` | `vswitcher-live`: the live multiview for the page in browsers, in a process of its own. It takes `vswitcher/multiview` over the card, encodes it there (H.264) and gives it to the server at a unix socket, only while somebody has the page open. All three parts of that way (this program, `live.rs` of `vs-server`, the player in `app/multiview.rs` of `vs-ui`) are `wstack-view` of zbynekdrlik/wstack, by one tag |
| `vs-pages` | `vswitcher-pages`: the web pages that go over the cameras, drawn by Chromium (CEF) without a window, in a process of its own. It learns from API v1 which ones, and the engine takes them over the card under the names that `vs_feed::page` gives. When the card failed it, its next start draws on the processor. The program itself is behind the feature `chromium`; the rules of loading (`page.rs`) are not |
| `vs-memory` | Keeps the memory of the engine, the recordings and the screens in the memory of the box, whatever other programs take |
| `vs-level` | How the bars of a meter move, the same for the sound of the program (`vs-media`) and of the stream (`vs-engine`), and whether pictures come without their sound |
| `vs-grid` | The genlock grid: slots, stamps and the clock |
| `vs-link` | `Link`: the questions of the server to the owner of the mixing logic, in one process (the simulator) or over a unix socket (the engine, `--link`): a connection for each question, a line of JSON there and back |
| `vs-server` | `vswitcher-server`, a process of its own on the strih: HTTP, WebSocket and their description, on port 8780. Reaches vswitcher only through `Link`. With the feature `ui` the page for a browser is in it. `rig.rs` is dcontroller's contract: status, settings, and the switch, which is the target `vswitcher.target` of systemd (`parts.rs`). `stream.rs` asks the stream computer every second whether the stream is live |
| `vs-ui` | That page: control, status, settings and layouts (Leptos, WASM). What it shows and sends is in plain modules with tests; `app/` only draws |
| `vs-words` | The Slovak words that the window and the page share |
| `vs-hand` | What a click and a double click on a field ask for, for the window and the page, and what a button and a key do in the window. It has no clock of its own, because a browser has none that Rust knows |
| `vs-client` | A connection to API v1 that comes back by itself, with the last state. For `vs-view` and `vs-pages` |
| `vs-feed` | Follows one of those pictures: connects again and again, says when it is too old to be shown. For `vs-view`, `vs-out`, the pages in the engine and NDI |
| `vs-view` | `vswitcher-view`: the operator's window with the multiview and the control bar. A client of API v1 like any other (`winit`, `wgpu`); the picture comes over the card (`feed.rs`) |
| `vs-out` | `vswitcher-output HDMI-1`: takes a connector away from X and shows the picture for it there, straight through Vulkan. One process for each connector, made anew after any trouble: a connector that was given back can be taken only by a new instance |
| `vs-tray` | `vswitcher-tray`: the icon in the bar of the strih, which says how vswitcher is and opens its page. Only the words and the picture are ours, the icon is `wstack-tray` of zbynekdrlik/wstack. A workspace of its own, because it needs GTK 3 to build: its checks run in its folder. The test clicks in the real menu over a D-Bus of its own |
| `vs-sim` | `vswitcher-sim`: the server and the logic with pretended cameras |

- The approved design is one text: https://github.com/zbynekdrlik/vswitcher/issues/1#issuecomment-7948240179. The API's ideas: `docs/API.md`.
- Check: `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo nextest run`, `cargo deny check`, `python3 -m unittest discover -s scripts`.
- The tests of `vs-gpu` need `mesa-vulkan-drivers` (Vulkan on the processor) and fail without it. After a change of its Vulkan calls run them also under `VK_LAYER_KHRONOS_validation` 1.4 with `validate_sync` and `syncval_shader_accesses_heuristic`: it sees a missing barrier that lavapipe forgives. The 1.3.275 of Ubuntu 24.04 reports false hazards. So does 1.4 where several layers are made at once (`every_page_and_ndi_source_comes_from_its_own_address`, `after_a_failure_of_the_card_new_pictures_are_awaited`): it takes every shader to use the whole buffer of the layers, and each layer has a place of its own in it (`Room`). And so it does with the Mesa 26.2 of `~/lvp26`, in almost every test: take the system's own lavapipe. nextest shows the messages of a test that passed only with `--success-output immediate`.
- The tests of `vs-media` look into the files with `ffmpeg` and `ffprobe` (with `libx265`), and those of `vs-look` compare a LUT with `ffmpeg`; they fail without them.
- The tests of `vs-view` and `vs-out` need `xvfb`: each test has a desktop of its own, and those of the window use a real mouse and keyboard there.
- `unsafe` is only in `vs-gpu`, in `feed.rs` of `vs-view`, in `card/`, `card.rs` and `alone.rs` of `vs-media`, in `chromium/handlers.rs` of `vs-pages`, and in `vulkan.rs`, `screen.rs` and `stage.rs` of `vs-out`.
- **What needs real hardware is tried on strih-snv, not on dev1** (owner, 24.12.2026, #39): `gh workflow run rig.yml --ref dev`, once for a pull request and when CI is green, or by hand `scripts/rig.sh card|release ARCHIVE` (`scripts/pack-tests.sh`, `scripts/pack.sh`). It takes the lease, tries the card tests or the whole release in the place of OBS, and puts back what cut before. The terms are in `scripts/rig_test.py`; it stays away from an event by dcontroller's plan. An own trial that records for an hour or more goes into a folder of its own: beside the real recordings it could count as a service, and an older service would be deleted for it. `--at pp` is the strih in Poprad. Needed after a change of `offer.rs`, `canvas.rs`, `pack.rs`, `stand.rs`, `vs-feed`, `feed.rs`, `guest/page.rs`, `card.rs` of `vs-pages`, the takes, `card.rs` or `card/` of `vs-media` or `vs-out`: the mutation and the coverage check leave these files out.
- Only the validation layer needs dev1: the card tests under it, with the driver's Vulkan part unpacked in the home folder (`apt-get download libnvidia-gl-580`, `dpkg -x`; the same version as the kernel's module, `library_path` of its `nvidia_icd.json` changed to `libEGL_nvidia.so.0`, because there is no X): `VK_DRIVER_FILES=… LD_LIBRARY_PATH=… cargo nextest run -j 2 -p vs-view -p vs-engine --test card`, and with `libGLX_nvidia.so.0` in its place (it needs X, and Xvfb is enough) `cargo nextest run -p vs-out --features card -E 'test(card::)'`.
- **The pages with the real Chromium** (`nasm`, `cmake`, `ninja-build`; it draws on the processor, so no card and no screen is needed): `CEF_PATH=~/cef cargo test -p vs-pages --features chromium --test chromium`, and clippy with the same feature. Chromium is downloaded into `CEF_PATH`; without it every `target` gets 1.6 GB of its own. How Chromium gives its pictures on a card (`Canvas::take`) can be seen only on a strih, and so can NDI, in and out.
- The tests of a crate are one program, `tests/all/main.rs`, and a new file is a module there: every program more links the whole crate again. nextest gives each test a process of its own.
- **The page in real browsers**: `scripts/build-ui.sh`, `cargo build -p vs-sim --features ui`, then `npm ci && npm test` in `e2e/` (Chromium and WebKit). The browsers come from `/opt/ms-playwright`, which airuleset fills (zbynekdrlik/airuleset#1532).
- **A release** is an archive with everything that a strih needs; how it is installed and what belongs to the box is in `docs/INSTALL.md`. `CEF_PATH=~/cef scripts/pack.sh DIR` makes it (all of it is a release build, so it takes long) and `scripts/check-pack.sh DIR` installs it in an empty home folder and looks at it. CI does both for every pull request, and on `main` it publishes the version. What is published never changes.
- A test reads the examples in `docs/API.md` and sends its requests to a real server, so change them together with the code.
- The simulator runs on dev1 as the user service `vswitcher-sim` (`systemd/`), at `http://dev1.lan:8780`. After a change of the API, the logic or the page: `scripts/build-ui.sh && cargo build --release -p vs-sim --features ui`, copy it to `~/.local/bin`, restart the service.

Technologies outside the house stack, approved by the owner on 22.12.2026:

<!-- airuleset:stack-exception Vulkan through ash — https://github.com/zbynekdrlik/vswitcher/issues/1#issuecomment-7947449095 -->
<!-- airuleset:stack-exception wgpu with winit — https://github.com/zbynekdrlik/vswitcher/issues/1#issuecomment-7947449095 -->
<!-- airuleset:stack-exception CEF — https://github.com/zbynekdrlik/vswitcher/issues/1#issuecomment-7947449095 -->

Vulkan (`ash`) mixes the pictures in the engine, `wgpu` with `winit` draws the operator's screen, CEF renders the web pages that go on air.

## Where the current state is described

- What the strih's OBS does today: `docs/HANDOVER.md` and `.claude/rules/` in zbynekdrlik/obs, and its open tickets.
- The strih boxes, their install and the release E2E: zbynekdrlik/camera-box.
- The rig test, the lease and the map: zbynekdrlik/dcontroller.
- Shared video code (JPEG XS, capture): zbynekdrlik/vstack. Dante code: zbynekdrlik/dstack. The icon in the bar: zbynekdrlik/wstack. A need or a bug in them goes there as a ticket.

Ask the linked projects with `peer_send`; `peers` lists them with the topic of each link.

## Access

Through the `fleet` MCP server: `linux-strih-snv` and `linux-strih-pp` (owner, 22.12.2026), no other machine. Both cut live productions with OBS today, and the `obs` and `camera-box` projects work on them too. Ask airuleset over peer when the work needs another machine.

Nothing of vswitcher runs on a strih without the lease of the rig, not even a short trial beside OBS. Agree the time with camera-box over peer and take the lease in vswitcher's own name (the owner allowed it for `strih-snv` on 22.12.2026, how: https://github.com/zbynekdrlik/vswitcher/issues/1#issuecomment-7967902735): the gateway refuses vswitcher while another project holds it, also when that project gave the time. A look (files, `nvidia-smi`) needs none. Never `tcpdump` on its network card: that cost OBS three pictures in ten and holes in the sound (zbynekdrlik/camera-box#1656).
