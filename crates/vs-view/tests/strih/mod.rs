//! A strih that only pretends, behind the real server.

// Each test program uses a part of it.
#![allow(dead_code)]

use tokio::net::TcpListener;
use tokio::runtime::Runtime;
use vs_api::{Signal, State};
use vs_server::Identity;

pub struct Strih {
    runtime: Runtime,
    simulator: vs_sim::Simulator,
    pub address: String,
}

impl Strih {
    pub fn start(listen: &str) -> Self {
        let runtime = Runtime::new().unwrap();
        let setup = vs_sim::strih("test");
        let identity = Identity {
            version: setup.version.clone(),
            box_name: setup.box_name.clone(),
        };
        let (simulator, address) = runtime.block_on(async {
            let simulator = vs_sim::start(setup, None).await.unwrap();
            let listener = TcpListener::bind(listen).await.unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let router = vs_server::router(identity, simulator.link.clone());
            tokio::spawn(vs_server::serve(listener, router, std::future::pending()));
            (simulator, address)
        });
        Self {
            runtime,
            simulator,
            address,
        }
    }

    pub fn state(&self) -> State {
        let watch = self.runtime.block_on(self.simulator.link.watch());
        watch.unwrap().state
    }

    pub fn set_signal(&self, source: &str, signal: Signal) {
        let control = vs_sim::Control::from(&self.simulator);
        let set = control.set_signal(source.into(), signal);
        self.runtime.block_on(set).unwrap();
    }
}
