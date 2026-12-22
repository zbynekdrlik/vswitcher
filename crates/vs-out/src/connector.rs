//! The connector as X knows it.

use anyhow::{Context, bail};
use tracing::info;
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt, SetConfig};
use x11rb::rust_connection::RustConnection;

/// The number that X gives to the connector with this name, as `xrandr` says it. When the desktop uses it, it
/// is taken out of there, for otherwise nobody else can have it.
pub(crate) fn free(name: &str) -> anyhow::Result<u32> {
    let (x, screen) = x11rb::connect(None).context("no X")?;
    let root = x.setup().roots[screen].root;
    let resources = x.randr_get_screen_resources_current(root)?.reply()?;
    let mut names = Vec::new();
    for output in resources.outputs {
        let about = (x.randr_get_output_info(output, resources.config_timestamp)?).reply()?;
        let found = String::from_utf8_lossy(&about.name).into_owned();
        if found != name {
            names.push(found);
            continue;
        }
        // X does not always know whether there is a screen (camera-box, 17.12.2026), so it is not asked.
        if about.crtc != x11rb::NONE {
            switch_off(&x, about.crtc, resources.config_timestamp)
                .with_context(|| format!("the desktop does not let {name} go"))?;
            info!("{name} is not a part of the desktop any more");
        }
        return Ok(output);
    }
    bail!("there is no connector {name}, there are {names:?}")
}

fn switch_off(x: &RustConnection, crtc: randr::Crtc, time: u32) -> anyhow::Result<()> {
    let nothing = x.randr_set_crtc_config(
        crtc,
        x11rb::CURRENT_TIME,
        time,
        0,
        0,
        x11rb::NONE,
        randr::Rotation::ROTATE0,
        &[],
    )?;
    let status = nothing.reply()?.status;
    if status != SetConfig::SUCCESS {
        bail!("{status:?}");
    }
    Ok(())
}
