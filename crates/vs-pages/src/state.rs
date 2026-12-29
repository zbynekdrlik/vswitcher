use std::collections::BTreeMap;

use vs_api::{Source, SourceKind, State};
use vs_client::{News, Remote};
use web_source::Wanted;

/// Gives `take` all pages that vswitcher at this address (a host with a port) wants, by the names of their sources, and
/// again with each of its states. Without vswitcher the pages go on as they are. It ends with what it returns.
pub fn follow(
    vswitcher: String,
    take: impl Fn(BTreeMap<String, Wanted>) + Send + 'static,
) -> std::io::Result<Remote> {
    Remote::start("vswitcher-pages", vswitcher, move |news| {
        if let News::State(state) = news {
            take(all(&state));
        }
        true
    })
}

fn all(state: &State) -> BTreeMap<String, Wanted> {
    let named = |source: &Source| Some((source.id.as_str().to_owned(), wanted(source)?));
    state.sources.iter().filter_map(named).collect()
}

fn wanted(source: &Source) -> Option<Wanted> {
    if source.kind != SourceKind::Page {
        return None;
    }
    Some(Wanted {
        address: source.address.clone()?,
        zoom: source.zoom.unwrap_or(100),
        reloads: source.reloads.unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use serde_json::json;
    use vs_sim::Strih;

    use super::*;

    const LONG: Duration = Duration::from_secs(10);

    fn page(address: &str, zoom: u32, reloads: u32) -> Option<Wanted> {
        let address = address.into();
        Some(Wanted {
            address,
            zoom,
            reloads,
        })
    }

    #[test]
    fn the_pages_of_the_state_are_wanted_as_it_says() {
        let strih = Strih::start("127.0.0.1:0");
        // It has an address too, but it is no page.
        strih.set_address("sp-program", "SP-program", None);
        strih.set_address("bible", "http://bible/", None);
        let (give, given) = channel();
        let _remote = follow(strih.address.clone(), move |all| drop(give.send(all))).unwrap();
        let until = |wanted: [Option<Wanted>; 3]| {
            loop {
                let mut all = given.recv_timeout(LONG).expect("never as wanted");
                if ["bible", "ableset", "sp-program"].map(|name| all.remove(name)) == wanted {
                    return;
                }
            }
        };
        strih.set_address("ableset", "http://ableset/", Some(360));
        let ableset = || page("http://ableset/", 360, 0);
        until([page("http://bible/", 100, 0), ableset(), None]);
        let reload = json!({"name": "reload", "args": {"source": "bible"}});
        strih.command(serde_json::from_value(reload).unwrap());
        until([page("http://bible/", 100, 1), ableset(), None]);
        strih.set_address("bible", "", None);
        until([None, ableset(), None]);
        // Without vswitcher nothing is taken away. That it is gone is noticed at once.
        drop(strih);
        while let Ok(all) = given.recv_timeout(Duration::from_secs(1)) {
            assert_eq!(all.get("ableset"), ableset().as_ref());
        }
    }
}
