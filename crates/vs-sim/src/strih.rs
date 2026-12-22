//! A strih that only pretends, behind the real server: for the tests of the programs that talk to one.

use tokio::net::TcpListener;
use tokio::runtime::Runtime;
use vs_api::{Command, Outcome, Signal, State};
use vs_server::Identity;

use crate::{Control, Simulator};

/// It works until it is dropped, on threads of its own.
pub struct Strih {
    runtime: Runtime,
    simulator: Simulator,
    pub address: String,
}

impl Strih {
    pub fn start(listen: &str) -> Self {
        let runtime = Runtime::new().unwrap();
        let setup = crate::strih("test");
        let identity = Identity {
            version: setup.version.clone(),
            box_name: setup.box_name.clone(),
        };
        let (simulator, address) = runtime.block_on(async {
            let simulator = crate::start(setup, None).await.unwrap();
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

    pub fn command(&self, command: Command) -> Outcome {
        let done = self.simulator.link.command(command);
        self.runtime.block_on(done)
    }

    pub fn set_signal(&self, source: &str, signal: Signal) {
        let control = Control::from(&self.simulator);
        let set = control.set_signal(source.into(), signal);
        self.runtime.block_on(set).unwrap();
    }
}
