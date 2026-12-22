# vswitcher

Our own vision mixer. It replaces OBS on the strih, the box that cuts the cameras (owner, 22.12.2026, zbynekdrlik/airuleset#1508). Until the takeover the `obs` project keeps the strih running.

## Where the current state is described

- What the strih's OBS does today: `docs/HANDOVER.md` and `.claude/rules/` in zbynekdrlik/obs, and its open tickets.
- The strih boxes, their install and the release E2E: zbynekdrlik/camera-box.
- The rig test, the lease and the map: zbynekdrlik/dcontroller.
- Shared video code (JPEG XS, capture): zbynekdrlik/vstack. Dante code: zbynekdrlik/dstack. A need or a bug in them goes there as a ticket.

Ask the linked projects with `peer_send`; `peers` lists them with the topic of each link.

## Access

Through the `fleet` MCP server: `linux-strih-snv` and `linux-strih-pp` (owner, 22.12.2026), no other machine. Both cut live productions with OBS today, and the `obs` and `camera-box` projects work on them too. Ask airuleset over peer when the work needs another machine.
