# vswitcher API v1

For everything that controls or reads vswitcher: the Companion module (`vswitcher-simple` in zbynekdrlik/companion-updater), tally, shading, autofocus, dcontroller, presenter, the release test. Nothing in it comes from obs-websocket.

The exact description is made from the code and served by vswitcher itself: a page to read at `/api/v1/docs`, OpenAPI at `/api/v1/openapi.json`, and JSON Schema of the WebSocket messages at `/api/v1/messages.json`. This file explains the ideas. A test (`crates/vs-server/tests/all/documentation.rs`) sends the requests below to a real server and reads the other examples with its types, so they are true.

## Basics

- HTTP `http://<strih>:8780/api/v1/...`, WebSocket `ws://<strih>:8780/api/v1/ws`. JSON everywhere.
- **WebSocket** is for a module: the whole state at connect, every change at once, commands on the same connection.
- **HTTP** has the same commands and the same state, for scripts and for Companion's generic HTTP buttons.
- **Ids, not names.** `cam1` ... `cam7`, `moderatori`, `bible`, `camera-info`, `ableset`, `presenter`, `moderatori-page`, `moderatori-ndi`, `sp-program`, and what people add in the settings. An id never changes; the name shown to people (`name`) can. A module builds its lists from `sources`: a page, an NDI source or a scene can be added and deleted while vswitcher runs.
- **Commands say the wanted result** (`"on": true`), so sending one twice does no harm. `"toggle"` exists for simple buttons. The exceptions are `take`, which swaps preview and program each time, and `"next"` for false colour.
- **v1 only grows.** New fields, commands, messages and new values of the words in the state (a new `kind` of source, a new `code` of an alert) may come; a client passes over what it does not know. A change that would break a client becomes v2.
- No password inside the strih's network, as with OBS today. Each client says its name (`hello` over WebSocket, the header `x-client` over HTTP), and the log keeps who sent which command. A web page may use the API only from the strih itself; a page from elsewhere asks its own server to do it.

## State

`GET /api/v1/state`, and the first WebSocket message:

```json state
{
  "api": 1,
  "version": "0.1.0",
  "box": "strih-snv",
  "rev": 1842,
  "atMs": 1797932512033,
  "program": "cam5",
  "preview": "cam2",
  "transition": { "active": true, "kind": "fade", "durationMs": 500, "from": "cam2" },
  "fades": { "sourcesMs": 500, "cgMs": 500 },
  "tally": { "program": ["cam5", "cam2"], "preview": ["cam2"] },
  "cg": {
    "presenter":  { "state": "on",  "fadeMs": 500 },
    "sp-program": { "state": "off", "fadeMs": 500 }
  },
  "scenes": {
    "cam5": [ { "source": "cam5", "on": true }, { "source": "cg", "on": true } ],
    "moderatori": [ { "source": "cam3", "on": true }, { "source": "moderatori-page", "on": true } ],
    "cg": [ { "source": "sp-program", "on": false }, { "source": "presenter", "on": true } ]
  },
  "moderatori": { "camera": "cam3", "over": "moderatori-page" },
  "grading": { "source": "cam3" },
  "crew": { "cam4": false },
  "recording": { "active": true, "since": "2026-12-22T10:00:00+01:00", "file": "2026-12-22 10-00-00.mkv" },
  "cameraRecordings": {
    "cam2": { "active": true, "since": "2026-12-22T10:00:00+01:00", "file": "2026-12-22 10-00-00 cam2.mkv", "withProgram": true }
  },
  "recorder": { "programMbps": 20, "cameraMbps": 100, "withProgram": ["cam5"], "disk": { "freeGb": 60, "mayGoGb": 287, "minutesLeft": 354 } },
  "sound": { "signal": "ok", "delayMs": 64 },
  "sources": [
    { "id": "cam5", "name": "Cam 5", "kind": "camera", "signal": "ok", "zoom": 100 },
    { "id": "cam6", "name": "Cam 6", "kind": "camera", "signal": "lost", "zoom": 105 },
    { "id": "moderatori", "name": "Moderatori", "kind": "composition", "signal": "ok" },
    { "id": "bible", "name": "Bible", "kind": "page", "signal": "ok", "address": "http://bible.example/", "zoom": 100, "reloads": 0 },
    { "id": "sp-program", "name": "SP-program", "kind": "ndi", "signal": "ok", "address": "SP-program", "transparent": true }
  ],
  "views": {
    "crew": {
      "width": 1920, "height": 1080,
      "areas": [
        { "x": 0, "y": 0, "width": 1920, "height": 1080, "cols": 2, "rows": 1,
          "fields": [ { "source": "program", "falseColor": "off" }, { "source": "cam4", "falseColor": "red-video" } ] }
      ]
    }
  },
  "luts": [ { "id": "warm", "name": "Look 709", "points": 65 } ],
  "previews": {
    "width": 3840, "height": 540,
    "areas": [
      { "x": 0, "y": 0, "width": 3840, "height": 540, "cols": 4, "rows": 1,
        "fields": [ { "source": "cam5", "falseColor": "off" }, { "source": "cam6", "falseColor": "off" },
                    { "falseColor": "off" }, { "falseColor": "off" } ] }
    ]
  },
  "outputs": { "HDMI-1": { "show": "program" } },
  "ndi": {
    "program": { "name": "2ME PGM", "show": "program", "on": true, "signal": "ok", "receivers": 2 }
  },
  "stream": { "source": "stream", "live": "yes" },
  "health": { "missed": 2, "missedAtStart": 2 },
  "buttons": ["cam5", "cam6", "moderatori", "bible"],
  "measurementCode": false,
  "alerts": [ { "code": "source_lost", "source": "cam6", "text": "Cam 6 nemá obraz" } ]
}
```

- `atMs` is the time of the picture of the program from which on all of this holds, in whole ms since 1970, rounded down. A cut is seen first in the picture of that time, and a fade begins with it. The pictures are on the grid that all boxes of the rig share, 30 in a second, and those in a recording have the same times. So whoever has the pictures finds the change in them. For a recording of the program that is done already: the lists that lie beside it say what was on air in it (`docs/INSTALL.md`). An older vswitcher does not have `atMs`.
- `program` is the target from the first frame of a fade; `transition.from` is the source that is fading away, only while `active` is true.
- `fades` says how long a fade takes when the command does not say it: between two sources, and of a CG layer. `durationMs` and `fadeMs` are the length of the running fade or the last one.
- `tally` lists the **cameras** really seen. With `moderatori` on air and camera 3 in it, `tally.program` is `["cam3"]`. During a fade both cameras are in it. A lamp needs nothing else.
- `cg.*.state` is `off`, `fading-in`, `on` or `fading-out`.
- `scenes` says what is seen when a source is cut, by its id: the sources in the scene from below, each switched `on` or off, as under [Scenes and sources](#scenes-and-sources). The scene `cg` is CG, and `cg` as a source in another scene is the place where CG lies over it. `cg` of the state has the same sources by their ids, with their fades. An older vswitcher does not have `scenes`.
- `moderatori` is a short form of the scene `moderatori`: `camera` is the highest camera in it that is there, and `over` the highest page or NDI source that is on.
- `kind` is `camera`, `composition` (Moderatori, and the scenes that people added), `page` or `ndi`. The `signal` of a composition is that of the highest camera seen in it, and without a camera that of the highest of the others. A page and an NDI source have an `address`; one without it is not used.
- `signal` is `ok`, `late`, `lost`, or `off` for a source of which nothing has come yet: since the start, and of a page or an NDI source also since it has another address or the graphics card was opened again. A page or an NDI source that has an address and is `off` raises the alert `source_lost` too; a camera does not, because it may be left at home.
- `views` are the layouts of the pictures put together from fields: `multiview`, `crew` (for the cameramen), `shading` and, since 1.13.0, `shading-big`. A field shows a source, or `program`, `preview`, `grading`, `cg` (all layers of CG together; the source of a layer shows that one alone, also while it is off), or with `status` whether vswitcher keeps up: the numbers of `GET /performance` in words and colours, one panel in each view, across the neighbouring fields of a row that have it. It needs 60 percent of the width of the view, and it is in the first place that has room for it. The width and the height are even. `falseColor` paints the brightness of a field in colours: `red-video`, `arri` or `spectrum`; `off` leaves it as it is. `lut:<id>` shows the field through an own LUT, one of the `luts`. The multiview itself is live in the page, over a WebSocket at `/api/v1/views/multiview/live`, and since 1.13.0 so is each camera alone, without its scene, at `/api/v1/cameras/cam4/live`, no more than three different ones at once. Their messages are the page's own and change with it: a program takes the picture over NDI.
- `luts` are the LUTs that people gave to vswitcher, as under [Own LUTs](#own-luts), in the order in which they came. `points` is how many a side the file had. An older vswitcher does not have them.
- `previews` says where each camera is in one more picture, with all of them small, for programs that measure or need many small pictures. Nobody changes it. Each camera is in it as it comes: without a name, a frame, false colour and `zoom`. A field is black while the `signal` of its camera is `lost` or `off`, and one without `source` always. When more than five cameras come over JPEG XS, those that are seen only small are decoded in half of their size, as under [Cameras](#cameras). The levels of such a field stay: the mean within a quarter of a step of 256, the percentiles up to 99.9 within two. A single point can differ by twenty and more, so do not measure with the brightest one. An older vswitcher does not have it.
- `shading-big` is one large picture for the shading operator, 1920x1080 with one field, at first `grading`. Nothing lies over it, no name, no frame and no legend of `falseColor`; only a camera that stands still because nothing comes from it any more says so, and a source without a picture has the stripes for that. Its camera is decoded whole while somebody takes this picture, and not only because it is chosen here.
- `crew.cam4` shows camera 4 in the place of `ableset` in the view `crew`. The layout stays as it is.
- `recording` is the program with everything over it, as it goes on air. `cameraRecordings` has the cameras that are recorded alone, without CG; one that is not there is not recorded. `active` means that it was asked for, and `file` and `since` are there only while it is really being written. `repeated` says how many pictures of the file are the one before once more, because the right one did not come in time; without it there are none. When the file is missing for three seconds, the alert `not_recording` comes, with the camera in `source` and in `reason` why, when that is known: `disk_full`, `cannot_write`, `cannot_encode` or `no_picture`. `recording_cut` has it too. A camera `withProgram` ends with the recording of the program, as the settings say. When a recording was stopped and its last pictures are still not in the file after three seconds, `recording_cut` comes until they are; when they are lost, for a minute. The program and one camera are recorded without a loss; each further camera may cost those that run some pictures as it begins.
- `recorder` says with how many Mb/s it is recorded and how much room there is on the `disk`: `minutesLeft` says when the first file ends for want of room: of what is to be recorded now, or when nothing is, of what the next recording of the program begins with. Its `withProgram` are the cameras that begin with it (`recordWithProgram` of the settings). The last 2 GB stay free, and cameras leave room for the program besides: for what is still to come of its three hours (a strih can be told another number), and in the end for three hours, or for all of them when they are fewer. Then a camera ends with `not_recording` and the reason `disk_full`, the program goes on, and `minutesLeft` is for the program alone. The camera begins again in a new file when there is 1 GB more. A strih can be told to keep some room free: then the oldest recordings are deleted when there is less, also while others are written, and `mayGoGb` says how much may still go. It is in the time of `minutesLeft`, while `freeGb` is what is free now; without old recordings that may go it is left out. They go one after the other and only until there is enough room again: the oldest day first, and of a day the cameras before the program, whose lists go with it. No recording is too new for it when nothing older is left. What stays: files with other names than those that vswitcher gives, what was written in the last hour, a file whose times cannot be right or that has a second name on the disk, and one that somebody has open, for which the next one goes. The alert `old_recordings_stay` comes when a deleted file gives no room, and then nothing more goes until it does; when a file cannot be deleted and the others are not enough; and when the folder could not be read for a minute, and then nothing counts as room any more but what is free. Before 1.12.2 the last two days with a service stayed, and everything since the first of them. Before 1.12.0 nothing was ever deleted, and in the end the cameras left room for one hour of the program. Before 1.11.1 they left all three hours to the very end. Before 1.9.1 the cameras took the room from the program, and `minutesLeft` did not count those that were still to begin. Without `disk` the part of vswitcher that records does not run. When something is recorded and less than an hour is left, the alert `disk_low` comes.
- `sound` is the sound of the program, in the recordings and over NDI. Its `signal` is `off` when this vswitcher takes none; `lost` raises the alert `sound_lost`.
- `outputs` are the screens connected to the strih outside of its desktop, by the names of their connectors. Each shows `program` or `multiview`.
- `ndi` are the pictures that go out over NDI, by their ids. `name` is the name in the network after the one of the computer, and `show` is `program`, `preview`, `grading`, `cg`, one of the `views` or a source. The program has its sound with it. `receivers` says how many take it. One that is `on` and does not go out is `lost`, and the alert `ndi_lost` comes; a camera that is off goes out black, and that is `ok`.
- `stream` is there only when the settings have it. Its `source` is the one with the picture that the stream computer sends to the people, and `live` says whether they see it: `yes`, `no`, or `unknown` when nobody has said it for five seconds. In the views, the field that shows this source says so in the place of its name. It came in 1.9.0.
- `measurementCode` says that a code for measuring lies over the program: in the lower left corner, in the recording of the program, in what goes to the stream and in the program over NDI, but not in the views and not on the screens. The release test of the strih reads it: a number for each picture and the time of its slot. It is off after every start, and while it is on, the alert `measurement_code` says so.
- `health.missed` counts the pictures of the program since the start of vswitcher that were not made in their time; the one before stayed for them. It stands still when all is well. `missedAtStart` are those of them in the first ten seconds, when all of it is only being set up, so the difference says whether vswitcher keeps up.

## Cameras

`GET /api/v1/cameras` says how the pictures of each camera come. The numbers change all the time, so they are not in the state and nobody gets them without asking. They are counted anew once a second.

```json cameras
[
  { "camera": "cam1", "way": "jpeg-xs", "address": "0.0.0.0:7001", "signal": "ok",
    "received": 107893, "damaged": 0, "lost": 2, "leftOut": 1, "hasSignal": true, "shown": 107892, "repeated": 3, "dropped": 1, "surplus": 0, "offClock": 0,
    "latencyMs": 80, "resendHoldMs": 27, "asked": 14, "askedSlices": 1, "recovered": 13, "tooLate": 1 },
  { "camera": "cam6", "way": "ndi", "address": "CAM6", "signal": "off",
    "received": 0, "shown": 0, "repeated": 0, "dropped": 0, "surplus": 0, "offClock": 0, "latencyMs": 80 }
]
```

- `way` and `address` say where vswitcher takes the camera from: the port where it waits for JPEG XS, or the name of the NDI source or a part of it.
- All numbers count from the start of vswitcher. `received` are the pictures that came and were read, `damaged` those of them with a part missing, and `lost` those that should have been between them, by their times: they never came or could not be read, or the camera left them out itself. `leftOut` are those of the lost ones that the camera did not send, so that nothing happened to them on the way, and `hasSignal` says whether the box of the camera gets a picture from it: without one, for example while its battery is changed, it sends black. A box that does not say it yet has neither of the two. After more than ten seconds without a picture only those are lost that the camera has sent, as it says up to three seconds later: its way was cut (since 1.12.1). The others are not counted, because it was off or its clock was set, and none is when the box does not say it. A box that was started anew meanwhile does not know what it sent before. After half a second without a picture those with a part missing are not shown until a whole one comes, 30 of them at most, also over several pauses, because the part would be from before the pause; they are among the lost ones. Nor is one lost when the clocks of the strih and the cameras are set forwards together, as in the house at night (since 1.9.3). NDI does not say what was damaged or lost, so all four are left out there.
- `shown` counts the slots of the program with a new picture, and `repeated` those without one, in which the last picture stayed. `dropped` are pictures that came and were never shown, because they came too late, another one took their place, or vswitcher did not manage to read them. `surplus` are those of them that are no fault: a slot has room for one picture, and the camera sends more, for example 60 in a second for a program of 30. `offClock` are those whose time was far from the clock of the strih.
- `latencyMs` is how long after its capture a picture is mixed into the program. The stamp of the program is a little earlier than that: it is the slot two after the one of the capture.
- What does not come over JPEG XS is asked for again, and the picture waits for it for `resendHoldMs`. `asked` are the packets asked for again and `askedSlices` the slices of which nothing came, so that nobody knows how many packets they were. `recovered` are the packets that came then, and `tooLate` the slices that were not whole in time. When vswitcher begins to listen in the middle of a picture, it asks for the rest of that one too, so a few of them right after a start mean nothing. NDI says nothing of this, so all five are left out there.
- When more than five cameras come over JPEG XS, those that are seen only small are decoded in half of their width and height, until no more than five have come for a minute. Whole are always the program, the preview, the source of the grading, what is recorded or goes out over NDI, a camera that somebody has large in the page as long as no more than five are whole with it, and a camera in a field that is larger than 1200x675 (with a program of 1920x1080, and smaller when its `zoom` is above 100); in the view `shading-big` only while somebody takes that picture. A camera that is taken to the program without having been in the preview, whose recording begins or that somebody opens in the page or in `shading-big` has its first pictures there in half size, for about a tenth of a second.

## Sound

`GET /api/v1/sound` says how the sound of the program comes: what the state says at `sound`, and what is counted of it.

```json sound
{ "signal": "ok", "delayMs": 64, "packets": 6000132, "lost": 32, "gaps": 2, "underruns": 0 }
```

- All numbers count from the start of the recorder, which receives the sound, and they are told once a second. When the recorder starts again, they begin at 0. When it does not run or takes no sound, the four numbers are left out.
- `packets` are those that came from the Dante network. `lost` are the samples, 48,000 for a second, that were not there when they had to be heard, because they never came or came too late. From the first sound on that is also all the time in which no sound comes, to about a second.
- `gaps` are the breaks between the packets, and one more each time the Dante device of the recorder went away while it had sound.
- `underruns` says how often the sound did not go on where it ended: vswitcher took it from the device too late, the clock of the strih was set, or the latency of the device was set anew.

### Listening

`GET /api/v1/listen/program` is a WebSocket with the sound of the program, for a page that lets people hear it. It came in 1.13.0.

- Each binary message is 20 ms of it: a packet of Opus, stereo at 48 kHz, about 128 kbit/s. A page takes the player of `wstack-listen`, whose form this is, and a browser plays only after somebody pressed a key.
- A text says in Slovak why there is no sound, and holds until the next packet. An empty one says only that the server is there. Something comes at least every second, so a page can take three seconds of silence for a dead connection.
- It is encoded only while somebody listens, once for all of them. Whoever is too slow misses packets and goes on with the newest, so nobody hears it later and later.
- It is the sound as it comes from the console, without `delayMs`, which only the recordings and NDI have. The simulator gives a tone of 440 Hz, on the right quieter than on the left.

## Whether vswitcher keeps up

`GET /api/v1/performance` says how much room there is before a picture is lost. It is counted anew once a second.

```json performance
{
  "slotMs": 33.3,
  "seconds": [ { "longestMs": 6.4, "missed": 0 }, { "longestMs": 48.1, "missed": 1 } ],
  "missed": 3, "missedAt": "2026-12-24T10:41:52+01:00",
  "missedAtStart": 2, "readyAt": "2026-12-24T07:55:11+01:00",
  "cameras": [
    { "camera": "cam2", "reserveMs": 19, "lostInHour": 0, "leftOutInHour": 0, "quality": { "bitsPerPixel": 8, "lowestInHour": 8 } },
    { "camera": "cam3", "reserveMs": 18, "lostInHour": 12, "lastLoss": { "at": "2026-12-24T10:41:50+01:00", "secondsAgo": 260, "pictures": 2, "kind": "late" },
      "leftOutInHour": 3, "lastLeftOut": { "at": "2026-12-24T09:48:12+01:00", "secondsAgo": 3478, "pictures": 3 },
      "noSignal": { "since": "2026-12-24T10:03:36+01:00", "until": "2026-12-24T10:04:00+01:00", "seconds": 24 }, "quality": { "bitsPerPixel": 6, "lowestInHour": 4 } },
    { "camera": "cam6", "reserveMs": 21, "lostInHour": 0 }
  ],
  "stream": { "address": "stream-snv.lan:7100", "quality": { "bitsPerPixel": 8, "lowestInHour": 8 } },
  "computer": { "clockLocked": true, "cardPercent": 35, "cardCelsius": 48, "processorPercent": 20, "processorCelsius": 57, "memoryPercent": 48, "memoryLocked": true }
}
```

- `seconds` is the last minute, the newest second at the end. `longestMs` is the time that the slowest picture of the program took in it. It has to be ready within `slotMs`; when it is not, the next ones are `missed`, and the one before stays for them.
- `missed` counts from the start of vswitcher, as `health.missed` of the state, and `missedAt` is the time of the last one. Without it there was none. `missedAtStart` are those of the first ten seconds, which were over at `readyAt`: since then the others were missed.
- `reserveMs` of a camera is how long before it is mixed its picture is ready: the shortest time of the last ten seconds, under 0 when one was late, and left out when none came. `lostInHour` are the pictures of the last hour that were not seen as they were captured: `lost`, `damaged` and `dropped` of `GET /cameras` together, without what a camera sends over the slots of the program and without those of the first ten seconds after the camera came. When its way was cut for longer than that, it was there all the time, so what was lost then and just after it is among them.
- `leftOutInHour` are those of `lostInHour` that the camera did not send, so that nothing happened to them on the way, and `lastLeftOut` is the last time in that hour that it did so. `noSignal` is the last time in which the box of the camera got no picture from it and sent black: `since` when, `until` when, which is not there while it lasts, and for how many `seconds`. Two such times with less than ten seconds between them are told as one, from the beginning of the first to the end of the second. A box that does not say it yet has none of the three.
- `lastLoss` is the last time in that hour that other pictures were lost, and without it there was none: `at` is when, `pictures` how many, each less than ten seconds after the one before, and `kind` the worst that happened to them, `late` (it came when its time was over), `damaged` (a part of it was missing) or `lost` (it never came). What a camera did not send is `lost` too when its box does not say so.
- `stream` is the program on its way out of the strih over JPEG XS, and `address` is where it goes.
- `quality` is that of a stream over JPEG XS, and only what comes or goes that way has it. Its sender takes 4 to 8 bits a pixel: it goes down as soon as a picture is lost or late or its computer does not keep up, and up again by one after ten good seconds or more. `bitsPerPixel` is what it takes now. For a camera it is measured from what came, so a change is seen after three seconds; for the program it is told every five. `quality` is left out when no picture comes from the camera, and while nobody takes the program.
- `lowestInHour` is the lowest of the last hour. A sender begins at 4, so its way up in the first minute after it came does not count; a fall in that minute does, and so does the way up of a camera that was away for less than ten seconds.
- `clockLocked` says whether the clock of the strih goes with the one that all cameras go by, as dsync says it. `cardPercent` is how busy the graphics card is, and `processorPercent` all cores together; `cardCelsius` and `processorCelsius` are how hot they are, in °C. `memoryPercent` is how much of the memory of the strih all programs take; from 95 on the panel in the views and the Map of dcontroller warn of it. And `memoryLocked` says whether the one of the engine stays in place when others want it: without it a picture can wait for the disk. What cannot be read is left out.

## Commands

| Request | Body | Does |
|---|---|---|
| `POST /preview` | `{"source":"cam3"}` | puts a source in preview |
| `POST /take` | `{"kind":"cut"}` or `{"kind":"fade","durationMs":500}` | preview to program; the former program goes to preview |
| `POST /program` | `{"source":"cam3","kind":"cut"}` | straight to program |
| `POST /cg/presenter` | `{"on":true}` or `{"on":"toggle","fadeMs":200}` | CG from Presenter, on or off with a fade |
| `POST /cg/sp-program` | `{"on":true}` | CG from the NDI source SP-program |
| `POST /moderatori` | `{"camera":"cam1"}` | the camera in Moderatori |
| `POST /grading` | `{"source":"cam3"}` or `{"source":"program"}` | the picture for shading |
| `POST /crew` | `{"cam4":true}` | camera 4 over Ableset in the cameramen's picture |
| `POST /views/shading/false-color` | `{"area":1,"field":0,"falseColor":"arri"}` or `{"area":1,"field":0,"falseColor":"next"}` | false colour of one field of a view; `area` and `field` count from 0, as in the layout, and `next` is the type after the present one, with `off` and the own LUTs among them |
| `POST /views/shading/field` | `{"area":2,"field":1,"source":"cam6"}` or `{"area":2,"field":1,"source":null}` | what one field of a view shows, `null` for nothing; its false colour stays |
| `POST /views/shading/divide` | `{"area":2,"cols":3,"rows":2}` | divides an area of a view into 1 to 8 columns and rows; a field stays in its column and row, so its number can be another one afterwards; one that has no place in a smaller grid is there again in a larger one |
| `POST /recording` | `{"active":true}` | starts or stops the recording of the program |
| `POST /recording/cam2` | `{"active":true}` | starts or stops the recording of a camera alone |
| `POST /outputs/HDMI-1` | `{"show":"multiview"}` or `{"show":"program"}` | what an output to a screen shows |
| `POST /ndi/program` | `{"on":true}` or `{"on":"toggle"}` | turns an output over NDI on or off |
| `POST /measurement-code` | `{"active":true}` | puts a code for measuring over the program, or takes it off; only for tests |
| `POST /sources/bible/reload` | | loads a web page again; `reloads` counts it |

## Scenes and sources

What can be cut is a source, and what is seen then is its scene: a list of sources that lie over each other, all as large as the picture. `cam1` is both, the camera and the scene that is cut with it; in a scene it is always the camera itself, so a scene is never in another one. Everything here can be changed while it is on air, and is seen from the next picture. It came in 1.6.0.

| Request | Body | Does |
|---|---|---|
| `PUT /scenes/moderatori` | `{"items":[{"source":"cam3","on":true},{"source":"bible","on":true},{"source":"cg","on":false}]}` | what is in a scene, from below |
| `PUT /scenes/guests` | `{"name":"Hostia","items":[{"source":"cam2","on":true}]}` | adds a scene, which has to have a name |
| `PUT /scenes/moderatori/ableset` | `{}` or `{"on":false}` | puts a source over the others in a scene |
| `POST /scenes/moderatori/bible` | `{"on":"toggle"}` or `{"move":"up"}` | switches a source in a scene on or off, or moves it one place `up` or `down` |
| `DELETE /scenes/moderatori/ableset` | | takes a source out of a scene |
| `DELETE /scenes/guests` | | deletes a scene that was added |
| `PUT /sources/clock` | `{"kind":"page","name":"Hodiny","address":"http://clock.example/","zoom":150}` | adds a page or an NDI source |
| `PUT /sources/clock` | `{"name":"Čas"}` | changes what is said and leaves the rest |
| `DELETE /sources/clock` | | deletes a page or an NDI source |

- A list is sent whole and replaces the one before. Whoever changes one source in it asks for that alone, and what somebody else changes at the same time stays. A source is in a scene once; added again, it stays as it is. A camera covers everything under it.
- `cg` in a scene is the place of CG in it. What is not under it is over it, and a scene without it has no CG. In the scene `cg` itself, `on` is the switch of `POST /cg/<source>`, and it fades. A source that is added there is off when `on` does not say it, because CG is seen at once.
- An id has at most 32 small letters, digits and `-`, and is none of the words that already mean something, such as `program`. `PUT` with an id that is not there yet adds it. With `"new":true` it only adds: a scene or a source that is there already is refused with `exists`, so two people who add one at once do not overwrite each other.
- `POST /moderatori` puts another camera in the place of the highest one in Moderatori, switched on, and `moderatoriOver` of the settings another page or NDI source. `moderatori.camera` of the state is the highest camera that is on there, and without one the last that was.
- The scenes of the cameras, `moderatori` and `cg` are always there, but can be empty. The scene of a page or an NDI source can be deleted alone: then the source is seen alone, with CG over it. A deleted source is out of its own scene, the buttons and the views too. A source that is in program, in preview, in another scene or in an output over NDI is not deleted. When the last of the chosen `buttons` goes with it, the usual ones are back.
- There is room for 12 pages and NDI sources, 6 of them over each other with those of CG, and 32 compositions. More is refused with `full`.

## Layouts and settings

`GET` and `PUT /views/{multiview,crew,shading,shading-big}` read and change a layout, `GET` and `PUT /settings` the settings. A layout is replaced as a whole: what is left out of a field is then not there, so a field without `falseColor` is shown as it is. Whoever changes one thing of a layout asks for that with the commands above, and what somebody else changes at the same time stays.

```json settings
{
  "fadeMs": 500, "cgFadeMs": 500,
  "names": [ { "id": "cam1", "name": "Cam 1" } ],
  "addresses": [
    { "id": "bible", "address": "http://bible.example/", "zoom": 150 },
    { "id": "sp-program", "address": "SP-program", "transparent": false }
  ],
  "cameras": [ { "id": "cam3", "zoom": 105 } ],
  "moderatoriOver": "moderatori-page",
  "programMbps": 20, "cameraMbps": 100, "recordWithProgram": ["cam2"], "soundDelayMs": 64,
  "ndi": [ { "id": "program", "name": "2ME PGM", "show": "program", "on": true } ],
  "stream": { "source": "stream", "status": "http://stream-snv.lan:8910/api/status" },
  "buttons": ["cam5", "cam6", "moderatori", "bible"]
}
```

`PUT` always needs `fadeMs`, `cgFadeMs` and `names`, which may be empty. What is left out of `names`, `addresses` or `cameras` keeps what it has, and so do `addresses`, `cameras` and `moderatoriOver`, the page or the NDI source that lies over the camera in Moderatori. An address of a page starts with `http://` or `https://` and has no password in it; of an NDI source it is its name or a part of it; an empty one means that the source is not used. `zoom` says how large a page is drawn, 25 to 500 percent, as in a browser; left out, it stays.

`transparent` of an NDI source says whether the camera under it is seen where its picture covers nothing. With `false` the picture covers the whole camera and every pixel has the colour that the sender gives it: what covered nothing is mostly black, and what covered a part, as a soft edge, is as bright as the sender made it. Left out, it stays; it is `true` until somebody changes it. A change is seen within a picture or two of the source. It came in 1.5.0.

`zoom` of a camera says how large its picture is made, 100 to 200 percent. It grows from the middle and its edges are cut off, such as the bars that some cameras send. That is done when the picture comes, so the camera looks the same everywhere, also in its own recording. A change is seen at once.

`programMbps` and `cameraMbps` are the rates of the recordings, 1 to 120 Mb/s; `soundDelayMs` says how much later than it comes the sound belongs to the picture, -500 to 1000 ms; below zero it belongs to an earlier one. Left out, each of them stays. A recording that has its file keeps all of this until its end.

`recordWithProgram` are the cameras that are recorded together with the program: their recordings begin and end with its one. Another list holds from the next beginning. A camera that is recorded already goes on when the program ends, and one that was stopped stays stopped until the next beginning. Left out, the list stays.

`ndi` is the whole list of the outputs over NDI, up to 32: one that is not in it is gone, and left out, all of them stay. An `id` has small letters, digits and `-`, and every `name` is there once.

`stream` names the source with the picture that the stream computer sends to the people, and the address that says whether it is live. The server of vswitcher asks there every second. The answer is JSON, as restreamer gives it: the stream is live when `event_live` and `obs_streaming` are both `true`. It is not when `event_live` is `false`, whatever OBS does, or when `obs_streaming` is. An answer with `event_live` `true` and without `obs_streaming` says nothing, because OBS there does not answer. Nor does one that has no `event_live`, takes longer than a second, is longer than 256 kB or leads to another address. The address starts with `http://`, because vswitcher asks without encryption, and has no password in it. `null` takes the setting away, and so does deleting the source; left out, it stays. It came in 1.9.0.

`buttons` are the sources that have a button on the control screen in a browser, in their order, the same in the settings and in the state. An empty list means the cameras and the compositions; left out, the buttons stay.

## Own LUTs

A LUT from another program or from the maker of a camera can be given to vswitcher, and a field of a view is then seen through it, as with a false colour. The program and the recordings stay as they are. An output that shows the view has it as the view does. It came in 1.9.0.

| Request | Body | Does |
|---|---|---|
| `PUT /luts/warm` | `{"name":"Look 709","text":"LUT_1D_SIZE 2\n0 0 0\n1 0.9 0.7\n"}` | adds a LUT, or puts another file in its place |
| `DELETE /luts/warm` | | deletes a LUT |

- `text` is all that is in a `.cube` file, in 1D or 3D, as DaVinci Resolve and Premiere write it. A cube can have up to 65 points a side and a curve up to 65536; vswitcher keeps each as a cube with 65 a side, so nothing of a cube with 17, 33 or 65 is lost, and in another one or in a curve narrow bands and hard edges get a little softer. What cannot be read is refused with `bad_request`, and the message says why and in which line. The body can have up to 16 MB.
- The picture goes into the LUT as it is, in BT.709 with full RGB, so a LUT for a logarithmic picture is right only for a camera that sends one.
- A field has the LUT with the `falseColor` `lut:warm`. One that is not there is refused.
- `PUT` needs the `name`, which is shown to people. The fields with the LUT stay with it when its file is another one. With `"new":true` it only adds, as with a source, and the same goes for the letters of an id.
- The fields with a deleted LUT are shown as they are.
- There is room for 16 LUTs. More is refused with `full`.

## Answers

The answer to a command or a change is one of:

```json answers
{ "ok": true, "rev": 1843 }
{ "ok": true, "rev": 1843, "warning": "no_signal" }
{ "ok": false, "error": { "code": "unknown_source", "message": "no source 'cam9'" } }
```

- `ok` means vswitcher has done it, not only received it. For a fade it means the fade has started; its end comes as a change of state.
- HTTP uses 200, 400 (wrong request), 403 (a web page from another machine), 404 (no such source or address), 409 (not possible now), 501 (this vswitcher does not have what the command needs) and 503 (vswitcher does not answer). vswitcher leaves out a command it was too late for, so after 503 it can be sent again.
- When vswitcher starts again, everything that was chosen is there as it was: program, preview, CG, the camera of Moderatori, Grading, and camera 4 for the cameramen. A recording is made by another part of vswitcher and goes on while this one starts again. When the whole strih was started again, what was recorded goes on in new files if vswitcher is back within 15 minutes; later nothing is recorded until somebody begins it.
- Settings and layouts are in use at once and are stored behind it. When they do not get to the disk, the alert `not_stored` says so until they do; a restart in that time would bring the old ones back.
- A second fade during a fade is refused with `transition_active`. A cut during a fade ends it at once.
- A source without a picture can be put on air, also a camera into Moderatori that is on air, and CG can be turned on without one; the answer then carries the warning.
- What is still used is not deleted: 409 with `in_use`, and the message says where.
- CG asked for again while it still fades goes on; with a `fadeMs` it goes on with that length, so `"fadeMs":0` takes it off at once.

## WebSocket

The commands have the same names as the addresses, with the body in `args`. `cg` takes the source there too, as `layer`, `output` the connector, `reload` the source, and `false-color`, `field` and `divide` the view. `settings` has the body of `PUT /settings`; only a whole layout and an own LUT are changed over HTTP alone. `delete-lut` has the LUT in `lut`. The recording of a camera is `camera-recording` with the camera in `source`.

```json messages
client: { "type": "hello", "client": "companion-snv" }
server: { "type": "change", "rev": 1843, "atMs": 1797932512966, "set": { "program": "cam2", "preview": "cam5" } }
client: { "type": "command", "id": "17", "name": "take", "args": { "kind": "fade" } }
server: { "type": "result", "id": "17", "ok": true, "rev": 1844 }
client: { "type": "command", "id": "18", "name": "cg", "args": { "layer": "presenter", "on": "toggle" } }
client: { "type": "command", "id": "19", "name": "reload", "args": { "source": "bible" } }
client: { "type": "command", "id": "21", "name": "camera-recording", "args": { "source": "cam2", "active": true } }
client: { "type": "command", "id": "20", "name": "output", "args": { "output": "HDMI-1", "show": "program" } }
client: { "type": "command", "id": "22", "name": "false-color", "args": { "view": "shading", "area": 1, "field": 0, "falseColor": "next" } }
client: { "type": "command", "id": "23", "name": "field", "args": { "view": "shading", "area": 2, "field": 1, "source": "cam6" } }
client: { "type": "command", "id": "24", "name": "divide", "args": { "view": "shading", "area": 2, "cols": 3, "rows": 2 } }
client: { "type": "command", "id": "26", "name": "measurement-code", "args": { "active": false } }
client: { "type": "command", "id": "25", "name": "settings", "args": { "fadeMs": 800, "cgFadeMs": 500, "names": [], "addresses": [], "cameras": [] } }
client: { "type": "level", "channels": [ { "peakDb": -14.2, "heldDb": -9.8 }, { "peakDb": -15.0, "heldDb": -10.1 } ], "lufs": -18.4 }
client: { "type": "command", "id": "27", "name": "scene", "args": { "scene": "moderatori", "items": [ { "source": "cam3", "on": true }, { "source": "cg", "on": true } ] } }
client: { "type": "command", "id": "28", "name": "scene-item", "args": { "scene": "moderatori", "source": "cg", "on": "toggle" } }
client: { "type": "command", "id": "32", "name": "add-scene-item", "args": { "scene": "moderatori", "source": "ableset" } }
client: { "type": "command", "id": "33", "name": "delete-scene-item", "args": { "scene": "moderatori", "source": "ableset" } }
client: { "type": "command", "id": "29", "name": "delete-scene", "args": { "scene": "guests" } }
client: { "type": "command", "id": "30", "name": "source", "args": { "source": "clock", "kind": "page", "name": "Hodiny" } }
client: { "type": "command", "id": "31", "name": "delete-source", "args": { "source": "clock" } }
client: { "type": "command", "id": "34", "name": "delete-lut", "args": { "lut": "warm" } }
client: { "type": "command", "id": "35", "name": "stream", "args": { "status": "http://stream-snv.lan:8910/api/status", "live": true } }
client: { "type": "state" }
server: { "type": "alive", "rev": 1844 }
```

- The first message is `{"type":"state","state":{...}}` with the whole state.
- `change` carries every changed top-level part whole; the client replaces that part. One that is not there any more is `null`; until now that is only `stream`. `rev` grows by one with each change, and `atMs` is the one of the new state. After a gap the client asks for `state` again; a client that is too slow gets it without asking.
- The change a command made comes before its `result`.
- `alive` comes every second. Nothing for 3 seconds means the connection is dead: connect again and take the new whole state.
- The server sends a WebSocket ping with it, which the libraries answer by themselves. A client that has not been heard for 3 seconds is disconnected: what it sent into a network that stands still must not be done later, when nobody expects it any more.
- After `unavailable`, vswitcher does not answer and the server ends the connection: the commands behind that one would only wait. Connect again.
- The command `recorder` and the message `level` are only for the part of vswitcher that writes the recordings and sends over NDI. `recorder` says every second what it does. `level` says about thirty times a second how loud the program is, for the meter in the multiview: `peakDb` is the bar of a channel and `heldDb` its highest peak of the last moments, both in dBTP, and `lufs` the loudness of the last three seconds, which silence does not have. It has no answer, and the state does not have it.
- The command `stream` is only for the server of vswitcher. It says what the stream computer has answered, and which address was asked: when the settings have another one meanwhile, or none, it is refused with `not_found`.
- All clients see the same changes, whoever caused them: the Stream Deck, the mouse on the multiview, the phone.

## For the Map of dcontroller

These addresses follow the contract of the services on the rig, version 2 (`docs/rig-service-contract.md` in zbynekdrlik/dcontroller). `GET /api/status` says what runs here and how it is:

```json status
{
  "app": "vswitcher", "version": "1.9.1", "run_id": "18f3d078c0198ed0",
  "health": "warn", "problems": ["Cam 1 nemá obraz"],
  "contract": 2,
  "machine": { "name": "strih-snv", "addresses": ["10.0.0.22"] },
  "state": "on", "switchable": true,
  "links": [
    { "id": "camera/cam2", "to": "cam2", "kind": "jpeg-xs", "direction": "up", "health": "ok", "problems": [],
      "detail": "0.0.0.0:7002: kvalita 8 bpp, za hodinu najmenej 6; snímky: prijaté 107892, poškodené 0, stratené 1, neposlané kamerou 1, nezobrazené 1, zopakované 3" },
    { "id": "camera/cam1", "to": "cam1", "kind": "jpeg-xs", "direction": "up", "health": "warn",
      "problems": ["nemá obraz"],
      "detail": "0.0.0.0:7001: snímky: prijaté 58211, poškodené 0, stratené 0, neposlané kamerou 0, nezobrazené 0, zopakované 49681" },
    { "id": "source/sp-program", "to": "SP-program", "kind": "ndi", "direction": "up", "health": "ok", "problems": [],
      "detail": "RESOLUME-SNV (SP-program)" },
    { "id": "web/presenter-snv.lan", "to": "presenter-snv.lan", "kind": "web", "direction": "up", "health": "ok",
      "problems": [], "detail": "Bible, Presenter" },
    { "id": "program", "to": "stream-snv", "kind": "jpeg-xs", "direction": "down", "health": "ok", "problems": [],
      "detail": "stream-snv.lan:7100: kvalita 8 bpp, za hodinu najmenej 8" }
  ],
  "sources": { "cam1": "lost", "cam2": "ok", "bible": "ok", "moderatori-ndi": "off", "sp-program": "ok" },
  "name": "vswitcher", "box": "strih-snv", "uptimeS": 3600
}
```

- A camera that sends nothing is told at its link. It is among the `problems` only while it is in program, because between the services the cameras are off.
- `sources` has the `signal` of every source by its name, the same as in the state: `ok`, `late`, `lost` or `off`, and `unknown` for one that only a newer engine knows. So whoever checks one of them reads `/sources/sp-program` and needs no place in a list. It is empty while vswitcher is off, and also while it is on and its engine does not answer: `health` is `bad` then. So a name that is missing says that nobody knows.
- An NDI source that is set has a link too, `source/<name>`. Its `to` is the name of the stream without its machine, `SP-program` of `RESOLUME-SNV (SP-program)`. Set the whole name as the address, as NDI programs list it: a part of it is enough for the picture, but the stream in it can only be guessed. It is `warn` while no picture comes, and among the `problems` only while it is seen.
- The web pages have a link for each host, `web/<host>`, with the names of its pages in `detail`. Its `to` is the host as the address names it, in small letters, and with the port when that is not the usual one of http or https: `songs-snv.lan` and `songs-snv.lan:8940` are two links. It is `warn` while one of its pages has no picture or comes late, and its own `problems` say which one; that is among the `problems` of vswitcher only while the page is seen. Only pages that somebody wants are judged: one that is on in a scene, one of CG, and one that is seen in program, in preview, in a field of a view or in an NDI output that is on. A host with no such page has `"state": "off"`, which no other link has.
- The link `program` goes to the machine that takes the program. It is `warn` while nobody takes it.
- A memory of the strih that is almost full, from 95 % on, is among the `problems` and makes the `health` `warn`: pictures can come late then.
- What comes or goes over JPEG XS has its `quality` in `detail`, in bits a pixel, now and the lowest of the last hour, as `GET /api/v1/performance` says it. A lower one alone is no `warn`.
- `version` is the one of the server, and so of the page. The engine makes the pictures in a process of its own and can have another one: that is `version` in the state.
- `PUT /api/state` with `{"state":"off"}` switches everything but the server off, and it stays off after a restart of the strih; `{"state":"on"}` switches it on. The answer, 202 with the status, comes when it is done. While it is off, API v1 answers 503.
- `GET` and `PUT /api/config` are the settings above, with maps in the place of the lists, `GET /api/schema` describes them, and `GET /api/sources` has what can be chosen. `PUT` needs `If-Match` with the `ETag` of the settings that were changed, and answers 412 when somebody else has changed them meanwhile. What is in the scenes is there too, but not what the operator chooses with a button: the scene `cg` does not say what is on, and in `moderatori` the camera is called `moderatori`, whichever it is. All of it is put back in one step or nothing: a source in `pages` or `ndiSources` and a scene that vswitcher does not have are made again, and those that only vswitcher has stay. What was kept before 1.7.0 has neither, and nothing is made from it. `stream` has the source as the name of its only part, and none when there is no stream; what was kept before 1.9.0 does not have it and leaves it as it is. What is said of a source that is not there, or is of another kind now, is left out, and an output over NDI that showed it goes on with what it shows now.

## What a Companion module can make of it

- **Actions:** the commands above. The sources of CG are those of the scene `cg`.
- **Feedbacks:** source in program (red), in preview (green), CG on, recording, a camera recorded alone, source without a picture.
- **Variables:** names of program and preview, camera in Moderatori and Grading, recording time, first alert.
- **Presets:** generated from `sources`, so a new camera gets its button by itself.

## Simulator

`vswitcher-sim` is the real server and the real mixing logic without pictures, so a client can be made before vswitcher runs on a strih. Its cameras, CG and recording only pretend. It can lose a camera on request, at an address outside the API:

`PUT /sim/sources/cam6/signal` with `{"signal":"lost"}`, and `{"signal":"ok"}` to get it back.
