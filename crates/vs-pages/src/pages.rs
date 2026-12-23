use std::collections::BTreeMap;
use std::time::Instant;

use vs_api::{Source, SourceId, SourceKind, State};

use crate::page::{Order, Page, Tab, Wanted};

/// All pages that vswitcher wants, by their sources.
#[derive(Default)]
pub struct Pages {
    pages: BTreeMap<SourceId, Page>,
    /// The number of the last tab.
    tabs: u64,
}

impl Pages {
    /// Takes over which pages vswitcher wants.
    pub fn follow(&mut self, state: &State) {
        let mut wanted: BTreeMap<_, _> = (state.sources.iter())
            .filter_map(|source| Some((source.id.clone(), wanted(source)?)))
            .collect();
        for (id, page) in &mut self.pages {
            page.want(wanted.remove(id));
        }
        self.pages.retain(|_, page| page.is_wanted());
        for (id, wanted) in wanted {
            let mut page = Page::new(id.as_str());
            page.want(Some(wanted));
            self.pages.insert(id, page);
        }
    }

    /// Whether the tab is still needed. If not, it has to be closed.
    pub fn has(&self, tab: Tab) -> bool {
        self.pages.values().any(|page| page.has(tab))
    }

    pub fn is_wanted(&self, id: &SourceId) -> bool {
        self.pages.contains_key(id)
    }

    /// The addresses of the pages that are shown.
    pub fn shown(&self) -> Vec<(SourceId, String)> {
        let address = |(id, page): (&SourceId, &Page)| Some((id.clone(), page.address()?.into()));
        self.pages.iter().filter_map(address).collect()
    }

    /// Somebody tried to reach the server of the page that a source shows at this address.
    pub fn tried(&mut self, source: &SourceId, address: &str, is_there: bool) {
        if let Some(page) = self.pages.get_mut(source) {
            page.tried(address, is_there);
        }
    }

    /// Whether the browser draws nothing any more.
    pub fn are_too_silent(&self) -> bool {
        self.pages.values().any(Page::is_too_silent)
    }

    /// What has to be done now.
    pub fn step(&mut self, now: Instant) -> Vec<Order> {
        let Self { pages, tabs } = self;
        let number = || {
            *tabs += 1;
            Tab(*tabs)
        };
        let mut number = number;
        (pages.values_mut())
            .filter_map(|page| page.step(now, &mut number))
            .collect()
    }

    /// The server has begun to answer with this HTTP status. That comes before the first picture.
    pub fn answered(&mut self, tab: Tab, status: i32, now: Instant) {
        self.each(|page| page.answered(tab, status, now));
    }

    /// The browser goes to the page, or from there to another one. Its server has not answered yet.
    pub fn goes(&mut self, tab: Tab) {
        self.each(|page| page.goes(tab));
    }

    pub fn loaded(&mut self, tab: Tab, now: Instant) {
        self.each(|page| page.loaded(tab, now));
    }

    /// There is no connection to the server where the browser went last.
    pub fn unreachable(&mut self, tab: Tab, why: &str, now: Instant) {
        self.each(|page| page.unreachable(tab, why, now));
    }

    /// The tab cannot be used, or not any more.
    pub fn failed(&mut self, tab: Tab, why: &str, now: Instant) {
        self.each(|page| page.failed(tab, why, now));
    }

    /// The tab has drawn a picture. Gives the source and the address that it is shown for, if it is.
    pub fn drawn(&mut self, tab: Tab, now: Instant) -> Option<(SourceId, String)> {
        let mut pages = self.pages.iter_mut();
        pages.find_map(|(id, page)| Some((id.clone(), page.drawn(tab, now)?.to_owned())))
    }

    /// A page knows its own tabs.
    fn each(&mut self, tell: impl FnMut(&mut Page)) {
        self.pages.values_mut().for_each(tell);
    }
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
    use vs_core::Switcher;

    use super::*;

    fn state(addresses: &[(&str, &str)]) -> State {
        let mut state = Switcher::new(vs_desk::strih("test", "0.0.0"))
            .unwrap()
            .state();
        for (id, address) in addresses {
            let mut sources = state.sources.iter_mut();
            let source = sources.find(|s| s.id.as_str() == *id).unwrap();
            source.address = Some((*address).into());
        }
        state
    }

    fn opened(orders: Vec<Order>) -> Vec<(u64, String, u32)> {
        let one = |order| match order {
            Order::Open {
                tab, address, zoom, ..
            } => (tab.0, address, zoom),
            Order::DrawAgain(tab) => panic!("{tab:?}"),
        };
        orders.into_iter().map(one).collect()
    }

    #[test]
    fn the_pages_of_the_state_are_opened_and_closed() {
        let now = Instant::now();
        let mut pages = Pages::default();
        pages.follow(&state(&[]));
        assert_eq!(pages.step(now), []);

        let mut both = state(&[
            ("bible", "http://bible/"),
            ("ableset", "http://ableset/"),
            ("sp-program", "SP-program"),
        ]);
        let ableset = both.sources.iter_mut().find(|s| s.id.as_str() == "ableset");
        ableset.unwrap().zoom = Some(360);
        pages.follow(&both);
        let wanted = [
            (1, "http://ableset/".into(), 360),
            (2, "http://bible/".into(), 100),
        ];
        assert_eq!(opened(pages.step(now)), wanted);
        assert!(pages.is_wanted(&"bible".into()) && !pages.is_wanted(&"sp-program".into()));

        // Each tab speaks for its own page.
        for tab in [1, 2] {
            pages.answered(Tab(tab), 200, now);
        }
        pages.loaded(Tab(1), now);
        pages.loaded(Tab(2), now);
        pages.goes(Tab(1));
        assert_eq!(pages.step(now), [Order::DrawAgain(Tab(2))]);
        assert_eq!(pages.drawn(Tab(1), now), None);
        let bible = ("bible".into(), "http://bible/".into());
        assert_eq!(pages.drawn(Tab(2), now), Some(bible));
        assert!(!pages.are_too_silent());
        pages.failed(Tab(2), "it crashed", now);
        assert!(!pages.has(Tab(2)) && pages.is_wanted(&"bible".into()));

        pages.follow(&state(&[("ableset", "http://ableset/")]));
        assert!(!pages.has(Tab(1)), "it has another size");
        assert!(!pages.is_wanted(&"bible".into()));
        let again = opened(pages.step(now));
        assert_eq!(again, [(3, "http://ableset/".into(), 100)]);
        assert!(pages.has(Tab(3)));
        pages.unreachable(Tab(3), "no way there", now);
        assert!(!pages.has(Tab(3)) && pages.is_wanted(&"ableset".into()));
    }

    #[test]
    fn a_reload_of_the_state_loads_a_page_again() {
        let now = Instant::now();
        let mut pages = Pages::default();
        let mut state = state(&[("bible", "http://bible/")]);
        pages.follow(&state);
        assert_eq!(opened(pages.step(now)).len(), 1);
        pages.follow(&state);
        assert_eq!(pages.step(now), []);
        let bible = state.sources.iter_mut().find(|s| s.id.as_str() == "bible");
        bible.unwrap().reloads = Some(1);
        pages.follow(&state);
        assert_eq!(opened(pages.step(now)).len(), 1);
    }

    #[test]
    fn only_the_page_whose_server_was_away_is_loaded_again() {
        let mut now = Instant::now();
        let mut pages = Pages::default();
        pages.follow(&state(&[
            ("bible", "http://bible/"),
            ("ableset", "http://ableset/"),
        ]));
        assert_eq!(opened(pages.step(now)).len(), 2);
        assert_eq!(pages.shown(), []);
        pages.answered(Tab(2), 200, now);
        pages.loaded(Tab(2), now);
        pages.step(now);
        let bible = ("bible".into(), "http://bible/".into());
        assert_eq!(pages.shown(), [bible]);
        pages.answered(Tab(1), 200, now);
        pages.loaded(Tab(1), now);
        pages.step(now);
        assert_eq!(pages.shown().len(), 2);
        for is_there in [false, false, true] {
            pages.tried(&"bible".into(), "http://bible/", is_there);
            pages.tried(&"presenter".into(), "http://presenter/", is_there);
        }
        now += std::time::Duration::from_millis(100);
        let again = opened(pages.step(now));
        assert_eq!(again, [(3, "http://bible/".into(), 100)]);
    }

    #[test]
    fn one_page_of_a_silent_browser_is_enough() {
        let mut now = Instant::now();
        let mut pages = Pages::default();
        pages.follow(&state(&[("bible", "http://bible/")]));
        let start = now;
        while !pages.are_too_silent() {
            assert!(now - start < std::time::Duration::from_secs(60));
            for order in pages.step(now) {
                if let Order::Open { tab, .. } = order {
                    pages.answered(tab, 200, now);
                    pages.loaded(tab, now);
                }
            }
            now += std::time::Duration::from_millis(100);
        }
    }
}
