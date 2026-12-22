# vswitcher API v1 (draft for approval, 22.12.2026)

For everything that controls or reads the mixer: the Companion module (made by the owner), tally, shading, autofocus, dcontroller, presenter, the release test. Nothing in it comes from obs-websocket.

Once the code exists, the exact description is generated from the crate `vs-api` and served by the mixer itself at `/api/v1/docs` (OpenAPI for HTTP, JSON Schema for WebSocket messages). This file then only explains the ideas.

## Basics

- HTTP `http://<strih>:8780/api/v1/...`, WebSocket `ws://<strih>:8780/api/v1/ws`. JSON everywhere.
- **WebSocket** is for a module: the whole state at connect, every change at once, commands on the same connection.
- **HTTP** has the same commands and the same state, for scripts and for Companion's generic HTTP buttons.
- **Ids, not names.** `cam1` ... `cam7`, `moderatori`, `bible`, `camera-info`, `ableset`. An id never changes; the name shown to people (`name`) can. A module builds its lists from `sources`.
- **Commands say the wanted result** (`"on": true`), so sending one twice does no harm. `"toggle"` exists for simple buttons.
- **v1 only grows.** New fields and commands may come; a client ignores what it does not know. A change that would break a client becomes v2.
- No password inside the strih's network, as with OBS today. Each client says its name, and the log keeps who sent which command.

## State

`GET /api/v1/state`, and the first WebSocket message:

```json
{
  "api": 1,
  "version": "0.1.0",
  "box": "strih-snv",
  "rev": 1842,
  "program": "cam5",
  "preview": "cam2",
  "transition": { "active": false, "kind": "cut", "durationMs": 500, "progress": 0.0 },
  "tally": { "program": ["cam5"], "preview": ["cam2"] },
  "cg": {
    "presenter":  { "state": "on",  "fadeMs": 500 },
    "sp-program": { "state": "off", "fadeMs": 500 }
  },
  "moderatori": { "camera": "cam3" },
  "grading": { "source": "cam3" },
  "crew": { "cam4": false },
  "recording": { "active": true, "since": "2026-12-22T10:00:00+01:00", "file": "2026-12-22_10-00-00.mkv" },
  "sources": [
    { "id": "cam5", "name": "Cam 5", "kind": "camera", "signal": "ok" },
    { "id": "cam6", "name": "Cam 6", "kind": "camera", "signal": "lost" },
    { "id": "moderatori", "name": "Moderatori", "kind": "composition", "signal": "ok" },
    { "id": "bible", "name": "Bible", "kind": "page", "signal": "ok" }
  ],
  "outputs": [ { "id": "stream", "state": "ok" }, { "id": "ndi-pgm", "state": "ok" } ],
  "alerts": [ { "code": "source_lost", "source": "cam6", "text": "Cam 6 nemá obraz" } ]
}
```

- `tally` lists the **cameras** really seen. With `moderatori` on air and camera 3 in it, `tally.program` is `["cam3"]`. During a fade both cameras are in it. A lamp needs nothing else.
- `cg.*.state` is `off`, `fading-in`, `on` or `fading-out`.
- `signal` is `ok`, `late` or `lost`.

## Commands

| HTTP | WebSocket `name` | Body / `args` | Does |
|---|---|---|---|
| `POST /preview` | `preview` | `{"source":"cam2"}` | puts a source in preview |
| `POST /take` | `take` | `{"kind":"cut"}` or `{"kind":"fade","durationMs":500}` | preview to program; the former program goes to preview |
| `POST /program` | `program` | `{"source":"cam2","kind":"cut"}` | straight to program |
| `POST /cg/presenter`, `POST /cg/sp-program` | `cg` | `{"on":true}`, `false` or `"toggle"`; `fadeMs` optional; over WebSocket also `"layer":"presenter"` | CG on or off with a fade |
| `POST /moderatori` | `moderatori` | `{"camera":"cam3"}` | the camera in Moderatori |
| `POST /grading` | `grading` | `{"source":"cam3"}` or `"program"` | the picture for shading |
| `POST /crew` | `crew` | `{"cam4":true}` | camera 4 over Ableset in the cameramen's picture |
| `POST /recording` | `recording` | `{"active":true}` | starts or stops recording |
| `POST /sources/{id}/reload` | `reload` | `{"source":"bible"}` | loads a web page again |
| `GET`, `PUT /views/{multiview,crew,shading}` | HTTP only | a layout | reads or changes a layout, with false colour per field |
| `GET`, `PUT /settings` | HTTP only | settings | names, inputs, outputs, default fade |

Answer:

```json
{ "ok": true, "rev": 1843 }
{ "ok": false, "error": { "code": "unknown_source", "message": "no source 'cam9'" } }
```

- `ok` means the mixer has done it, not only received it. For a fade it means the fade has started; its end comes as a change of state.
- HTTP uses 200, 400 (wrong request), 404 (unknown source) and 409 (not possible now).
- A source without a picture can be put on air; the answer then carries `"warning":"no_signal"`.

## WebSocket

```json
client: { "type": "hello", "client": "companion-snv" }
server: { "type": "state", "state": { ... the whole state ... } }
server: { "type": "change", "rev": 1843, "set": { "program": "cam2", "preview": "cam5", "tally": { ... } } }
client: { "type": "command", "id": "17", "name": "take", "args": { "kind": "fade" } }
server: { "type": "result", "id": "17", "ok": true, "rev": 1844 }
server: { "type": "alive", "rev": 1844 }
```

- `change` carries every changed top-level part whole; the client replaces that part. `rev` grows by one with each change. A gap means the client asks for `{"type":"state"}` again.
- `alive` comes every second. Nothing for 3 seconds means the connection is dead: connect again and take the new whole state.
- All clients see the same changes, whoever caused them: the Stream Deck, the mouse on the multiview, the phone.

## What a Companion module can make of it

- **Actions:** the commands above.
- **Feedbacks:** source in program (red), in preview (green), CG on, recording, source without a picture.
- **Variables:** names of program and preview, camera in Moderatori and Grading, recording time, first alert.
- **Presets:** generated from `sources`, so a new camera gets its button by itself.

## Simulator

`vswitcher-sim`: the real server and the real mixing logic without pictures, one program that runs on any of our Linux boxes. Its seven cameras, CG and recording only pretend, and it can lose a camera on request. The module can be made and tested against it before the mixer runs on a strih.
