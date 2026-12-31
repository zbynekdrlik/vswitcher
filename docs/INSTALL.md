# How vswitcher is installed on a strih

Every version on `main` is a release on GitHub with two files: `vswitcher-vX.Y.Z-linux-amd64.tar.zst` and `SHA256SUMS` of it. The archive is the whole installation, for Ubuntu 24.04 and newer:

| In the archive | What |
|---|---|
| `bin/` | `vswitcher-engine`, `-server`, `-live`, `-view`, `-output`, `-media`, `-tray` |
| `pages/` | `vswitcher-pages` with the files of Chromium. It runs only from this folder |
| `systemd/` | The units, all of them for the user who has the desktop |
| `SHA256SUMS` | Of every file in it |

## Putting it there

As the user of the desktop, without root:

1. Unpack it in `~/.local/lib`. It makes `~/.local/lib/vswitcher-vX.Y.Z`.
2. `ln -sfn vswitcher-vX.Y.Z ~/.local/lib/vswitcher`. The units name their programs behind this link, so all of them change at once.
3. Copy `systemd/*` to `~/.config/systemd/user/`, then `systemctl --user daemon-reload`.
4. The first time: `systemctl --user enable` each unit that this box needs, `vswitcher-output@CONNECTOR` for each connector, and then `systemctl --user enable --now vswitcher-server vswitcher-tray vswitcher.target`.
5. Later the same with the new version: 1 to 3, because the units belong to the version, `systemctl --user enable` a unit that is new in it (`vswitcher-live` in 1.7.0), and then `systemctl --user restart vswitcher-server vswitcher-tray vswitcher.target`. The picture is gone for as long as the engine starts. Do 2 to 5 without a pause: a server and an engine of different versions need not understand each other, and a command that somebody gives meanwhile can be done although the answer says that it is not. The way back to an older version is the same, from step 2 on. To a version before 1.13.0, close a window with one camera (`#kamera/cam4`) first: the older page does not know that address and shows the control screen there, which cuts. Such a version leaves out the large picture for shading (`shading-big`) and says at its start that a part of the stored settings could not be used; and when an output over NDI shows that picture, choose something else for it before, or all outputs are left out. What the older version does not know it leaves out of the settings at its first change, for example how much a camera is enlarged; the file as it was stays beside it as `*.unread-1`. A version before 1.6.0 knows no scenes: the cameras, Moderatori and CG are there as they always were, with the camera and the page that were seen in Moderatori last, and what people added is gone. Before that, choose something else wherever an added scene or source is shown: one output over NDI with it makes the older version leave out all outputs, one field of a view the whole layout of that view, and with an added scene in program it starts with the first camera on air. The same holds for a version before 1.9.0 and an own LUT: a field that has it takes the whole layout of its view along, and the LUTs have to be given again later. The layouts stay as they are stored too: from a version before 0.14.0 the multiview has no panel that says whether vswitcher keeps up. It comes with *Stav* in the five empty fields of its last row, in the layouts of the page.

`vswitcher.target` holds the parts that make the picture and use it. It is what `PUT /api/state` turns off and on. The server and the icon are not in it and always run.

## What belongs to the box and is not in the archive

- **`~/.config/vswitcher/engine.env`**, needed: `OPTIONS=--box strih-snv --camera cam2=0.0.0.0:7002 ... --program HOST:PORT`, and `--output CONNECTOR=program` for each connector. Its name is the one that `xrandr` says on that box: `HDMI-0` on strih-snv, and NVIDIA counts from zero. `vswitcher-engine --help` has the rest, for example how long the program is held for sending again. A line of its own, `VSWITCHER_PROGRAM_WAITS=2`, is for strih-snv while stream-snv has its delay set for OBS: the program goes to it two slots later, and nothing else does. It is no option in `OPTIONS=`, because a version before 0.12.5 does not start with one that it does not know, and this line it overlooks. For the same reason `VSWITCHER_NDI=nstack` is a line too: cameras and sources over NDI are then received with our own library, `libnstack.so` in `/usr/lib/nstack` or in `NSTACK_DIR`, which tells in the log what is wrong with a stream. The file is private and not in the archive. When it cannot be used, the closed library takes its place, and the log says why. When it ended the engine, it is left alone from then on, until the engine was started once without that line. One that stands still does not end the engine, because the program goes on without its sources: the log says so after 20 seconds, and the next start leaves it alone.
- **`~/.config/vswitcher/media.env`**, needed: `FOLDER=` where the recordings go, and in `OPTIONS=` the Dante device that receives the sound. Its name and channels are dcontroller's, its slot is dstack's. A line of its own, `VSWITCHER_NDI=nstack`, sends the outputs over NDI through our own library, as the same line in `engine.env` does for what is received: the two are chosen apart, and a version before 1.4.0 overlooks it. When nstack cannot be opened or makes no output at all, the closed library takes its place, and the log says why. What it does for the first time is on trial: when it ends the process then, or has not come back from it for 20 seconds, the next start leaves it alone, until there was one without that line. One that does not come back when it is opened ends the process after ten seconds, before anything is recorded; one that stands still later holds up only the outputs, and those without a picture are told to be lost. A choice counts from the next start of `vswitcher-media`, which ends a recording and goes on in a new file. The program may take three hours, and the cameras leave room on the disk for what is still to come of them, at least for three, or for all of them when they are fewer. A line such as `VSWITCHER_PROGRAM_HOURS=5` makes it another whole number; with one that is none, or nothing after the sign, `vswitcher-media` does not start. Nothing is ever deleted unless the box asks for it: with the line `VSWITCHER_KEEP_FREE_GB=60` the oldest recordings go when less than 60 GB are free, one after the other until there are 60 again, whatever is recorded meanwhile, and what never goes is in `docs/API.md` under `recorder`. It is for the disk that has the recordings, so nothing else may fill it: whatever takes the room, recordings make place for it.
- **`view.env`, `tray.env`, `output-CONNECTOR.env`** in the same folder, when they need an option: the screen of the operator, the address of the page for a phone, another mode of a screen.
- **`/run/vstack/share`**, the folder in which programs pass pictures to each other on the graphics card. It has to be there after each boot and belong to the user of vswitcher, so it is made by `tmpfiles.d`. Programs of another user read them when `--share-group` of the engine names a group that they share.
- **`/etc/mediabox/machine.json`** says which machine it is. Without it the status says so.
- **The cores.** Nothing here chooses any. A box that keeps some for others says so in a drop-in (`CPUAffinity=`). Only the pages have a lower priority (`Nice=15`, and `LimitNICE=0` so that Chromium cannot raise it), so that its start does not make the cameras late. A `CPUWeight=` on any service of the user would undo that: systemd then divides the processor between services, and each gets the same.
- **The page in a window on a monitor of the strih**, for example with one camera for whoever drives a cable camera: `http://localhost:8780/#kamera/cam4`. A window that unpacks the live picture on the processor takes up to two cores for it, the same ones on which the cameras are unpacked. So its unit has `CPUSchedulingPolicy=idle`: it gets what they leave.
- **The memory.** The engine, the recordings and the screens keep their memory in place (`rig-memory` of vstack), so that no picture waits for the disk when another program takes the rest of it. For that the account may lock as much as it wants: `/etc/systemd/system/user@.service.d/vswitcher-memlock.conf` with `[Service]` and `LimitMEMLOCK=infinity`. It holds from the next start of the box, or of `user@UID.service`. Without it they run too, the log says that the memory can be put on the disk, and `memoryLocked` of `GET /api/v1/performance` is `false`.
- **The right to the card's render node** (`/dev/dri/renderD*`). Without it the driver opens the card, but not what Chromium has drawn on it. The user gets it with the session of the desktop, or for good in the group `render`. `vswitcher-pages` waits for it at its start for 20 seconds; after that the processor draws the pages, until the next start.
- **The right to `/dev/dri/card*`**, for the operator's window when its screen hangs on another card than the one that draws, as the panel of a notebook does. The window asks that card when the panel is between two pictures. Without the right the pictures go at once and can be torn there; the log of `vswitcher-view` says so. It comes in the same way as the one above, or with the group `video`.
- **`dleg.slice`.** `vswitcher-media` runs in it, because the network of Dante takes nothing from outside of it. Which programs may be in it on which box is dstack's to say.
- The sound card, NDI (`libndi`, found as OBS finds it) and the driver of the card are used as they are there.

## The first start

An empty vswitcher knows the sources but not where they come from. All of this is in *Nastavenia* and *Stav* of its page, or in one `PUT /api/v1/settings`:

- the addresses of the pages with their zoom, and the names of the NDI sources as they are on the network, `COMPUTER (NAME)`;
- what is in the scenes, for example which page or NDI source lies over Moderatori;
- the five outputs over NDI are off, because OBS sends the same names until it is stopped. Then they are switched on;
- what the stream computer sends to the people, small in the multiview: its picture as an NDI source, under *Stream* which source that is and the address that says whether it is live, for example `http://stream-snv.lan:8910/api/status`, and an area with this source over the field of the program. The areas are in `PUT /api/v1/views/multiview`, and a later one lies over the earlier ones. In the multiview of 2560x1440 with the program at the right, `{"x":2076,"y":496,"width":384,"height":216,"cols":1,"rows":1,"fields":[{"source":"stream"}]}` is its lower right corner, left of the meter of the sound. When this source has sound, a small meter at the right edge of its picture shows how loud it is. So the stream computer has to put the sound of the stream into that NDI output; without any sound the strip is orange and says "BEZ ZVUKU";
- the names of the cameras, how large each of them is made when it sends bars at its edges, the layouts, the quality of the recordings, and which cameras are recorded together with the program.

It keeps them, and also what is on air: after another start everything goes on as it was. A recording that ran goes on by itself in a new file when vswitcher is back within 15 minutes; after a longer time it has to be begun again.

Beside every recording of the program, such as `2026-12-27 10-00-00.mkv`, lie two lists of what was on air in it:

- `2026-12-27 10-00-00 cuts.json` is for an AI and for scripts, and says in itself how it is read: which camera was seen from when to when, whether it came with a cut or a fade, the graphics, and the cameras that were recorded alone meanwhile. All of it is in seconds and in pictures of the recording.
- `2026-12-27 10-00-00 cuts.xml` is the same for DaVinci Resolve and Premiere Pro (the XML of Final Cut Pro 7), a timeline with the program divided at each cut and the cameras under it. It names the files without a folder: keep it in one folder with the recordings, or show the editing program where they are.

They are there while it is still recorded, at most ten seconds behind. When they cannot be written, the log of `vswitcher-media` says why, and the recording goes on.

What vswitcher keeps itself is in `~/.local/state/vswitcher` (names, layouts, settings, the own LUTs, what is on air, what is recorded) and `~/.local/state/vswitcher-pages`. A new version leaves both.

The ports: 8780 for the API and the page, on every address of the box, and the ports of the cameras from `engine.env`. OBS uses the same ones for the cameras, so only one of the two can run.

## Seeing that it runs

`curl http://127.0.0.1:8780/api/status` says the version, `health` and `problems`; `GET /api/v1/cameras` says what comes from each camera.

`scripts/pack.sh` makes the archive and `scripts/check-pack.sh` installs it in an empty home folder and looks at it. CI does both for every pull request.
