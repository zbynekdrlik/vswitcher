//! dcontroller's contract for the services on the rig.

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::time::sleep;
use vs_api::*;
use vs_link::{Ask, Link, Questions, Request, Watch};
use vs_server::{About, Identity, Machine, Parts};
use vs_sim::Control;

struct Service {
    url: String,
    http: reqwest::Client,
}

impl Service {
    async fn with(about: About, link: Link) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = vs_server::router(about, link);
        tokio::spawn(vs_server::serve(listener, router, std::future::pending()));
        let http = reqwest::Client::new();
        Self { url, http }
    }

    async fn new() -> Self {
        let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
        Self::with(about(), simulator.unwrap().link).await
    }

    async fn get(&self, path: &str) -> Value {
        let answer = self.http.get(format!("{}{path}", self.url)).send();
        answer.await.unwrap().json().await.unwrap()
    }

    async fn put(&self, path: &str, body: &str) -> (StatusCode, Value) {
        let ask = self
            .http
            .request(Method::PUT, format!("{}{path}", self.url));
        let answer = ask.body(body.to_owned()).send().await.unwrap();
        (answer.status(), answer.json().await.unwrap())
    }

    /// The settings and their tag.
    async fn config(&self) -> (Value, String) {
        let url = format!("{}/api/config", self.url);
        let answer = self.http.get(url).send().await.unwrap();
        let tag = answer.headers()["etag"].to_str().unwrap().to_owned();
        (answer.json().await.unwrap(), tag)
    }

    async fn set_config(&self, config: &Value, tag: &str) -> (StatusCode, Value) {
        let ask = self.http.put(format!("{}/api/config", self.url));
        let answer = ask.header("if-match", tag).json(config).send();
        let answer = answer.await.unwrap();
        (answer.status(), answer.json().await.unwrap())
    }
}

fn about() -> About {
    About::new("9.8.7", "test-box")
}

/// A vswitcher that always answers with this state.
fn still(state: State) -> Link {
    with_numbers(state, Vec::new(), Performance::default())
}

/// And with these numbers.
fn with_numbers(state: State, cameras: Vec<Reception>, performance: Performance) -> Link {
    let (link, mut requests) = Link::new();
    let (changes, _) = tokio::sync::broadcast::channel(1);
    tokio::spawn(async move {
        while let Some(request) = requests.recv().await {
            match request {
                Request::Watch { reply } => {
                    let state = state.clone();
                    let changes = changes.subscribe();
                    drop(reply.send(Watch { state, changes }));
                }
                Request::Ask { ask, reply } => match ask {
                    Ask::Cameras => reply.send(&cameras),
                    Ask::Performance => reply.send(&performance),
                    other => panic!("the status needs no {other:?}"),
                },
                other => panic!("the status needs no {other:?}"),
            }
        }
    });
    link
}

async fn state() -> State {
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    simulator.unwrap().link.watch().await.unwrap().state
}

#[tokio::test]
async fn the_status_says_who_it_is_and_what_it_is_connected_to() {
    let about = About {
        machine: Identity::Known(Machine {
            name: "strih-snv".into(),
            addresses: vec!["10.77.9.22".parse().unwrap()],
        }),
        ..about()
    };
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let link = simulator.unwrap().link;
    let service = Service::with(about, link.clone()).await;
    let status = service.get("/api/status").await;
    let whole = json!({
        "app": "vswitcher", "name": "vswitcher", "version": "9.8.7", "contract": 2,
        "machine": {"name": "strih-snv", "addresses": ["10.77.9.22"]}, "box": "strih-snv",
        "state": "on", "switchable": false, "health": "ok", "problems": [],
    });
    for (key, value) in whole.as_object().unwrap() {
        assert_eq!(status[key], *value, "{key}");
    }
    let links = status["links"].as_array().unwrap();
    assert_eq!(links.len(), 15);
    let cam2 = json!({
        "id": "camera/cam2", "to": "cam2", "kind": "jpeg-xs", "direction": "up", "health": "ok", "problems": [],
        "detail": "0.0.0.0:7002: kvalita 8 bpp, za hodinu najmenej 8; snímky: prijaté 0, poškodené 0, stratené 0, neposlané kamerou 0, nezobrazené 0, zopakované 0",
    });
    assert_eq!(links[1], cam2);
    let program = json!({
        "id": "program", "to": "stream", "kind": "jpeg-xs", "direction": "down", "health": "ok", "problems": [],
        "detail": "stream.lan:7100: kvalita 8 bpp, za hodinu najmenej 8",
    });
    assert_eq!(links[14], program);
    let sp_program = json!({
        "id": "source/sp-program", "to": "SP-program", "kind": "ndi", "direction": "up", "health": "ok",
        "problems": [], "detail": "RESOLUME (SP-program)",
    });
    assert_eq!(links[8], sp_program);
    let bible = json!({
        "id": "web/bible.example", "to": "bible.example", "kind": "web", "direction": "up", "health": "ok",
        "problems": [], "detail": "Bible",
    });
    assert_eq!(links[10], bible);

    // With every start it is another one, but not with every question.
    assert_eq!(service.get("/api/status").await["run_id"], status["run_id"]);
    let next = Service::with(self::about(), link).await;
    assert_ne!(next.get("/api/status").await["run_id"], status["run_id"]);
}

#[tokio::test]
async fn too_little_memory_is_a_problem() {
    let state = state().await;
    let told = async |memory_percent| {
        let mut performance = Performance::default();
        performance.computer.memory_percent = Some(memory_percent);
        let link = with_numbers(state.clone(), Vec::new(), performance);
        let status = Service::with(about(), link).await.get("/api/status").await;
        (status["health"].clone(), status["problems"].clone())
    };
    assert_eq!(told(94).await, (json!("ok"), json!([])));
    let full = json!(["Pamäť strihu je takmer plná: 97 %"]);
    assert_eq!(told(97).await, (json!("warn"), full));
}

#[tokio::test]
async fn a_camera_without_a_picture_is_a_problem_of_vswitcher_only_when_it_is_seen() {
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None)
        .await
        .unwrap();
    let service = Service::with(about(), simulator.link.clone()).await;
    let control = Control::from(&simulator);
    control
        .set_signal("cam3".into(), Signal::Lost)
        .await
        .unwrap();
    let status = service.get("/api/status").await;
    assert_eq!(
        (&status["health"], &status["problems"]),
        (&json!("ok"), &json!([]))
    );
    let link = &status["links"][2];
    assert_eq!(
        (&link["to"], &link["health"]),
        (&json!("cam3"), &json!("warn"))
    );
    assert_eq!(link["problems"].as_array().unwrap().len(), 1);

    let program = Command::Program(ProgramArgs {
        source: "cam3".into(),
        kind: TransitionKind::Cut,
        duration_ms: None,
    });
    let Outcome::Done(_) = simulator.link.command(program).await else {
        panic!("cam3 is not in program");
    };
    let status = service.get("/api/status").await;
    assert_eq!(status["health"], "warn");
    let state = simulator.link.watch().await.unwrap().state;
    let text = &state
        .alerts
        .iter()
        .find(|a| a.source == Some("cam3".into()))
        .unwrap()
        .text;
    assert_eq!(status["problems"], json!([text]));
}

#[tokio::test]
async fn the_quality_of_every_stream_over_jpeg_xs_is_at_its_link() {
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let link = simulator.unwrap().link;
    let mut state = link.watch().await.unwrap().state;
    let mut cameras = link.cameras().await.unwrap();
    cameras.truncate(2);
    let mut performance = link.performance().await.unwrap();
    // Camera 2 comes over NDI, and camera 1 went down for a while.
    performance.cameras[1].quality = None;
    performance.cameras[0].quality = Some(Quality {
        bits_per_pixel: 7,
        lowest_in_hour: 4,
    });
    let links = async |state: &State, performance: &Performance| {
        let link = with_numbers(state.clone(), cameras.clone(), performance.clone());
        let status = Service::with(about(), link).await.get("/api/status").await;
        status["links"].as_array().unwrap().clone()
    };
    let told = links(&state, &performance).await;
    let detail = |n: usize| told[n]["detail"].as_str().unwrap();
    assert!(
        detail(0).starts_with("0.0.0.0:7001: kvalita 7 bpp, za hodinu najmenej 4; snímky: "),
        "{}",
        detail(0)
    );
    assert!(
        detail(1).starts_with("0.0.0.0:7002: snímky: "),
        "{}",
        detail(1)
    );

    // Nobody takes the program, and its target has no name.
    state.alerts = vec![
        Alert {
            code: AlertCode::SourceLost,
            source: Some("cam1".into()),
            text: "Cam 1 nemá obraz".into(),
            reason: None,
        },
        Alert {
            code: AlertCode::ProgramUnheard,
            source: None,
            text: "Program nikto neprijíma".into(),
            reason: None,
        },
    ];
    performance.stream = Some(Stream {
        address: "10.0.0.4:7100".into(),
        quality: None,
    });
    let program = json!({
        "id": "program", "to": "10.0.0.4", "kind": "jpeg-xs", "direction": "down", "health": "warn",
        "problems": ["Program nikto neprijíma"], "detail": "10.0.0.4:7100",
    });
    // Before it are the two cameras, the two NDI sources and the five pages.
    assert_eq!(links(&state, &performance).await[9..], [program]);
    // One from before 1.2.0 says nothing of it.
    performance.stream = None;
    assert_eq!(links(&state, &performance).await.len(), 9);
}

#[tokio::test]
async fn the_status_says_by_name_what_comes_and_has_a_link_for_every_ndi_source_that_is_set() {
    let mut state = state().await;
    let mut signal = |id: &str, signal| {
        let source = state.sources.iter_mut().find(|s| s.id.as_str() == id);
        source.unwrap().signal = signal;
    };
    signal("sp-program", Signal::Lost);
    signal("bible", Signal::Late);
    signal("cam3", Signal::Off);
    let mut set = |id: &str, address: Option<&str>| {
        let source = state.sources.iter_mut().find(|s| s.id.as_str() == id);
        source.unwrap().address = address.map(Into::into);
    };
    set("moderatori-ndi", None);
    set("sp-program", Some("RESOLUME-SNV (SP-program)"));
    let told = async |state: &State| {
        let service = Service::with(about(), still(state.clone())).await;
        service.get("/api/status").await
    };
    let status = told(&state).await;
    let sources = &status["sources"];
    let of = |id: &str| sources[id].as_str().unwrap();
    assert_eq!(
        ["sp-program", "bible", "cam3", "cam2", "moderatori"].map(of),
        ["lost", "late", "off", "ok", "ok"]
    );
    assert_eq!(sources.as_object().unwrap().len(), state.sources.len());
    let sp_program = json!({
        "id": "source/sp-program", "to": "SP-program", "kind": "ndi", "direction": "up", "health": "warn",
        "problems": ["nemá obraz"], "detail": "RESOLUME-SNV (SP-program)",
    });
    let links = status["links"].as_array().unwrap().iter();
    let ndi: Vec<_> = links.filter(|link| link["kind"] == "ndi").collect();
    assert_eq!(ndi, [&sp_program]);
    // Nobody sees it, so it is no problem of vswitcher.
    assert_eq!(status["health"], "ok");

    // The name of a stream can have brackets of its own, and a part of the whole name is enough.
    for (address, to) in [
        ("PC (Stage (left))", "Stage (left)"),
        ("(SP-program)", "SP-program"),
        ("SNV (SP-prog", "SP-prog"),
        ("SP-program", "SP-program"),
        ("Stage(left)", "Stage(left)"),
    ] {
        let source = state
            .sources
            .iter_mut()
            .find(|s| s.id.as_str() == "moderatori-ndi");
        source.unwrap().address = Some(address.into());
        assert_eq!(told(&state).await["links"][0]["to"], to);
    }
}

fn source_of<'a>(state: &'a mut State, id: &str) -> &'a mut Source {
    let mut sources = state.sources.iter_mut();
    sources.find(|source| source.id.as_str() == id).unwrap()
}

/// Switches a source on or off in every scene that it is in.
fn switch_in_scenes(state: &mut State, id: &str, on: bool) {
    for item in state.scenes.values_mut().flatten() {
        if item.source.as_str() == id {
            item.on = on;
        }
    }
}

#[tokio::test]
async fn the_status_has_one_link_for_every_server_of_the_pages() {
    let mut state = state().await;
    for (id, address) in [
        ("presenter", "http://Presenter.lan/graphics?key=secret"),
        // The usual port says nothing new.
        ("bible", "http://presenter.lan:80/bible"),
        ("moderatori-page", "https://names.example.org/"),
        // Another service of the same computer.
        ("camera-info", "http://presenter.lan:8000/names"),
        // One that no vswitcher would take has no host.
        ("ableset", "no address"),
    ] {
        source_of(&mut state, id).address = Some(address.into());
    }
    let told = async |state: &State| {
        let service = Service::with(about(), still(state.clone())).await;
        let status = service.get("/api/status").await;
        let links = status["links"].as_array().unwrap().iter();
        let web: Vec<_> = links
            .filter(|link| link["kind"] == "web")
            .cloned()
            .collect();
        (web, status["health"].clone())
    };
    let link = |host: &str, pages: &str| {
        json!({
            "id": format!("web/{host}"), "to": host, "kind": "web", "direction": "up", "health": "ok",
            "problems": [], "detail": pages,
        })
    };
    let names = link("names.example.org", "Moderatori – stránka");
    let cameras = link("presenter.lan:8000", "Camera info");
    let mut presenter = link("presenter.lan", "Bible, Presenter");
    let all = [names, presenter.clone(), cameras];
    assert_eq!(told(&state).await, (all.to_vec(), json!("ok")));

    // Its two pages are not well. Nobody sees them, so it is no problem of vswitcher.
    source_of(&mut state, "bible").signal = Signal::Lost;
    source_of(&mut state, "presenter").signal = Signal::Late;
    presenter["health"] = json!("warn");
    presenter["problems"] = json!(["Bible: nemá obraz", "Presenter: mešká"]);
    let (web, health) = told(&state).await;
    assert_eq!((&web[1], health), (&presenter, json!("ok")));

    // Switched off in one scene of two, it is still wanted.
    source_of(&mut state, "presenter").signal = Signal::Ok;
    presenter["problems"] = json!(["Bible: nemá obraz"]);
    let off = |source: &str| SceneItem {
        source: source.into(),
        on: false,
    };
    let scene = state.scenes.get_mut(&"moderatori".into()).unwrap();
    scene.push(off("bible"));
    assert_eq!(told(&state).await.0[1], presenter);

    // Switched off in both, it is not judged any more, also when its scene is chosen.
    switch_in_scenes(&mut state, "bible", false);
    state.preview = "bible".into();
    let ill = presenter.clone();
    presenter["health"] = json!("ok");
    presenter["problems"] = json!([]);
    assert_eq!(told(&state).await.0[1], presenter);

    // Without a scene of its own it is seen where it is chosen by itself: in a field of a view, in the preview, in the
    // program and in an output over NDI.
    state.scenes.remove(&"bible".into());
    state.preview = "cam1".into();
    assert_eq!(told(&state).await.0[1], ill);
    let areas = state.views.values_mut().flat_map(|view| &mut view.areas);
    for field in areas.flat_map(|area| &mut area.fields) {
        (field.source).take_if(|source| ["bible", "presenter"].contains(&source.as_str()));
    }
    assert_eq!(told(&state).await.0[1], presenter);
    state.preview = "bible".into();
    assert_eq!(told(&state).await.0[1], ill);
    state.preview = "cam1".into();
    assert_eq!(told(&state).await.0[1], presenter);
    state.program = "bible".into();
    assert_eq!(told(&state).await.0[1], ill);
    state.program = "cam2".into();
    for (on, wanted) in [(true, &ill), (false, &presenter)] {
        let output = state.ndi.values_mut().next().unwrap();
        (output.show, output.on) = ("bible".into(), on);
        assert_eq!(told(&state).await.0[1], *wanted);
    }

    // CG goes off and on all the time, and is no less connected.
    switch_in_scenes(&mut state, "presenter", false);
    assert_eq!(told(&state).await.0[1], presenter);

    // When nobody wants either page, the connection is off: one is in no scene any more, one is switched off.
    let cg = state.scenes.get_mut(&"cg".into()).unwrap();
    cg.retain(|item| item.source.as_str() != "presenter");
    presenter["state"] = json!("off");
    assert_eq!(told(&state).await.0[1], presenter);
    let scene = state.scenes.get_mut(&"moderatori".into()).unwrap();
    scene.push(off("presenter"));
    assert_eq!(told(&state).await.0[1], presenter);
}

/// Between the services Resolume and the computers with the pages are off.
#[tokio::test]
async fn a_page_or_an_ndi_source_is_a_problem_only_when_it_is_seen() {
    let mut state = state().await;
    let sources = ["presenter", "sp-program", "bible", "moderatori-ndi"];
    let lost = |id: &str| Alert {
        code: AlertCode::SourceLost,
        source: Some(id.into()),
        text: id.into(),
        reason: None,
    };
    state.alerts = sources.map(lost).into();
    let scene = |ids: &[&str]| ids.iter().copied().map(SceneItem::on).collect();
    let moderatori = scene(&["bible", "cam3", "moderatori-ndi"]);
    state.scenes.insert("moderatori".into(), moderatori);
    let told = async |state: &State| {
        let service = Service::with(about(), still(state.clone())).await;
        let status = service.get("/api/status").await;
        let is_well = status["problems"] == json!([]);
        assert_eq!(status["health"], if is_well { "ok" } else { "warn" });
        status["problems"].clone()
    };
    assert_eq!(told(&state).await, json!([]));
    let layer = |state: &mut State, layer, phase| state.cg.get_mut(&layer).unwrap().state = phase;
    layer(&mut state, SourceId::from("presenter"), CgPhase::On);
    assert_eq!(told(&state).await, json!(["presenter"]));
    layer(&mut state, SourceId::from("presenter"), CgPhase::Off);
    layer(&mut state, SourceId::from("sp-program"), CgPhase::FadingIn);
    assert_eq!(told(&state).await, json!(["sp-program"]));
    state.program = "bible".into();
    assert_eq!(told(&state).await, json!(["sp-program", "bible"]));
    // CG is not over Moderatori.
    state.program = "moderatori".into();
    layer(&mut state, SourceId::from("presenter"), CgPhase::On);
    assert_eq!(
        told(&state).await,
        json!(["moderatori-ndi"]),
        "and a camera covers Bible"
    );
    let with_cg = scene(&["cam3", "cg"]);
    state.scenes.insert("moderatori".into(), with_cg);
    assert_eq!(told(&state).await, json!(["presenter", "sp-program"]));
    let items = state.scenes.get_mut(&"moderatori".into()).unwrap();
    items[1].on = false;
    assert_eq!(told(&state).await, json!([]));
}

#[tokio::test]
async fn a_recording_that_does_not_run_and_a_vswitcher_that_does_not_answer_are_bad() {
    let mut state = state().await;
    let alert = |code, text: &str| Alert {
        code,
        source: None,
        text: text.into(),
        reason: None,
    };
    state.alerts = vec![
        alert(AlertCode::RecordingCut, "chýba koniec"),
        alert(AlertCode::NotRecording, "nenahráva sa"),
    ];
    let service = Service::with(about(), still(state)).await;
    let status = service.get("/api/status").await;
    assert_eq!(status["health"], "bad");
    assert_eq!(status["problems"], json!(["chýba koniec", "nenahráva sa"]));

    let service = Service::with(about(), Link::new().0).await;
    let status = service.get("/api/status").await;
    assert_eq!(
        (&status["health"], &status["state"]),
        (&json!("bad"), &json!("on"))
    );
    assert_eq!(status["problems"], json!(["Program strihu neodpovedá"]));
}

#[tokio::test]
async fn a_box_that_does_not_say_which_one_it_is_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("machine.json");
    let missing = Machine::read(&file).unwrap_err();
    assert!(
        format!("{missing:#}").contains("machine.json"),
        "{missing:#}"
    );
    fs::write(
        &file,
        r#"{"name":"cam2","venue":"snv","addresses":["10.77.9.2","127.0.0.1","169.254.3.4","0.0.0.0","10.77.7.2"]}"#,
    )
    .unwrap();
    let machine = Machine::read(&file).unwrap();
    let addresses = ["10.77.9.2", "10.77.7.2"].map(|it| it.parse().unwrap());
    assert_eq!(
        (machine.name.as_str(), machine.addresses),
        ("cam2", addresses.to_vec())
    );
    fs::write(&file, r#"{"name":" ","addresses":["10.77.9.2"]}"#).unwrap();
    let nameless = Machine::read(&file).unwrap_err();
    assert!(format!("{nameless:#}").contains("no name"), "{nameless:#}");

    let about = About {
        machine: Identity::In(file.clone()),
        ..about()
    };
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let service = Service::with(about, simulator.unwrap().link).await;
    let status = service.get("/api/status").await;
    assert!(status.get("machine").is_none(), "{status}");
    assert_eq!(
        (&status["health"], &status["box"]),
        (&json!("warn"), &json!(""))
    );
    assert_eq!(status["problems"].as_array().unwrap().len(), 1);

    // It is written there later, and the server goes on.
    fs::write(&file, r#"{"name":"cam2","addresses":["10.77.9.2"]}"#).unwrap();
    let status = service.get("/api/status").await;
    assert_eq!(
        (&status["health"], &status["box"]),
        (&json!("ok"), &json!("cam2"))
    );
}

/// What stands for `systemctl` in the folder: it keeps whether the parts are on in a file, writes down what it was
/// asked for, and waits as long as there is a file called `wait`. A start also waits while there is one called `hang`,
/// and with one called `silent` it says nothing at all.
fn systemctl(folder: &Path) -> Parts {
    let program = folder.join("systemctl");
    let text = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
case "$*" in
    "--user is-active vswitcher.target") echo $$ > pid; while [ -e silent ]; do sleep 0.02; done; cat is ;;
    "--user enable --now vswitcher.target") is=active ;;
    "--user disable --now vswitcher.target") is=deactivating ;;
    "--user show --property=ConsistsOf --value vswitcher.target") echo engine.service media.service ;;
    "--user stop vswitcher.target engine.service media.service") is=inactive ;;
    *) echo "not known: $*" >&2; exit 1 ;;
esac
[ -n "$is" ] || exit 0
echo "$*" >> asked
while [ -e wait ]; do sleep 0.02; done
[ "$is" != active ] || while [ -e hang ]; do sleep 0.02; done
[ ! -e broken ] || { echo "Unit is masked." >&2; exit 1; }
echo "$is" > is
"#;
    fs::write(&program, text).unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
    fs::write(folder.join("is"), "active\n").unwrap();
    Parts::by(program, "vswitcher.target")
}

async fn switchable() -> (Service, TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let about = About {
        parts: Some(systemctl(folder.path())),
        ..about()
    };
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let link = while_on(folder.path().into(), simulator.unwrap().link);
    (Service::with(about, link).await, folder)
}

/// A vswitcher that is there as long as the parts are, or as long as there is a file called `by-hand`.
fn while_on(folder: PathBuf, link: Link) -> Link {
    let (way, mut requests) = Link::new();
    tokio::spawn(async move {
        while let Some(request) = requests.recv().await {
            let is_on = fs::read_to_string(folder.join("is")).unwrap() == "active\n";
            if !is_on && !folder.join("by-hand").exists() {
                continue;
            }
            match request {
                Request::Watch { reply } => drop(reply.send(link.watch().await.unwrap())),
                Request::Ask { ask, reply } => match ask {
                    Ask::Cameras => reply.send(&link.cameras().await.unwrap()),
                    Ask::Performance => reply.send(&link.performance().await.unwrap()),
                    other => panic!("the switch needs no {other:?}"),
                },
                other => panic!("the switch needs no {other:?}"),
            }
        }
    });
    way
}

#[tokio::test]
async fn it_is_turned_off_and_on() {
    let (service, folder) = switchable().await;
    let status = service.get("/api/status").await;
    assert_eq!(
        (&status["state"], &status["switchable"]),
        (&json!("on"), &json!(true))
    );
    // Systemd knows it.
    assert_eq!(status["problems"], json!([]));

    let (code, status) = service.put("/api/state", r#"{"state":"off"}"#).await;
    assert_eq!(code, StatusCode::ACCEPTED);
    assert_eq!(
        (&status["state"], &status["health"]),
        (&json!("off"), &json!("ok"))
    );
    assert_eq!(
        (&status["links"], &status["sources"]),
        (&json!([]), &json!({}))
    );
    assert_eq!(service.get("/api/status").await["state"], "off");

    let (code, status) = service.put("/api/state", r#"{"state":"on"}"#).await;
    assert_eq!(
        (code, &status["state"]),
        (StatusCode::ACCEPTED, &json!("on"))
    );
    let asked = fs::read_to_string(folder.path().join("asked")).unwrap();
    let expected = [
        "--user disable --now vswitcher.target",
        // It is off when they have ended.
        "--user stop vswitcher.target engine.service media.service",
        "--user enable --now vswitcher.target",
    ];
    assert_eq!(asked.lines().collect::<Vec<_>>(), expected);
}

/// So the box can be given back also when vswitcher does not come up.
#[tokio::test]
async fn a_start_that_hangs_can_be_turned_off() {
    let (service, folder) = switchable().await;
    let (code, _) = service.put("/api/state", r#"{"state":"off"}"#).await;
    assert_eq!(code, StatusCode::ACCEPTED);
    let hang = folder.path().join("hang");
    fs::write(&hang, "").unwrap();
    let asked = || fs::read_to_string(folder.path().join("asked")).unwrap();
    let on = service.put("/api/state", r#"{"state":"on"}"#);
    let off = async {
        while !asked().contains("enable --now") {
            sleep(Duration::from_millis(10)).await;
        }
        let (code, answer) = service.put("/api/state", r#"{"state":"on"}"#).await;
        assert_eq!(code, StatusCode::CONFLICT, "{answer}");
        let start = Instant::now();
        let answer = service.put("/api/state", r#"{"state":"off"}"#).await;
        assert!(start.elapsed() < Duration::from_secs(3));
        answer
    };
    let (on, off) = tokio::join!(on, off);
    assert_eq!(off.0, StatusCode::ACCEPTED, "{}", off.1);
    assert_eq!(off.1["state"], "off");
    assert_eq!(on.0, StatusCode::CONFLICT, "{}", on.1);
    assert!(asked().ends_with("--user stop vswitcher.target engine.service media.service\n"));

    // And then on again, as if nothing had been.
    fs::remove_file(hang).unwrap();
    let (code, status) = service.put("/api/state", r#"{"state":"on"}"#).await;
    assert_eq!(
        (code, &status["state"]),
        (StatusCode::ACCEPTED, &json!("on"))
    );
}

#[tokio::test]
async fn a_vswitcher_that_was_started_by_hand_is_not_off() {
    let (service, folder) = switchable().await;
    let (_, status) = service.put("/api/state", r#"{"state":"off"}"#).await;
    assert_eq!(status["state"], "off");
    fs::write(folder.path().join("by-hand"), "").unwrap();
    let status = service.get("/api/status").await;
    assert_eq!(
        (&status["state"], &status["health"]),
        (&json!("on"), &json!("warn"))
    );
    assert_eq!(status["problems"].as_array().unwrap().len(), 1);
    assert_eq!(status["links"].as_array().unwrap().len(), 15);
    assert_eq!(status["sources"]["sp-program"], "ok");
}

#[tokio::test]
async fn a_systemd_that_does_not_answer_does_not_hold_the_status() {
    let (service, folder) = switchable().await;
    fs::write(folder.path().join("silent"), "").unwrap();
    let start = Instant::now();
    let status = service.get("/api/status").await;
    // dcontroller waits for 2 s.
    assert!(start.elapsed() < Duration::from_millis(1800));
    assert_eq!(
        (&status["state"], &status["health"]),
        (&json!("on"), &json!("warn"))
    );
    assert_eq!(status["problems"].as_array().unwrap().len(), 1);
    // Nobody is left waiting.
    let pid = fs::read_to_string(folder.path().join("pid")).unwrap();
    let process = Path::new("/proc").join(pid.trim());
    let end = Instant::now() + Duration::from_secs(5);
    while process.exists() {
        assert!(Instant::now() < end, "it still waits");
        sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn it_says_why_it_was_not_turned_off() {
    let service = Service::new().await;
    let (code, answer) = service.put("/api/state", r#"{"state":"off"}"#).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(answer["error"].is_string(), "{answer}");

    let (service, folder) = switchable().await;
    for wrong in ["", r#"{"state":"half"}"#, r#"{"state":"off","now":true}"#] {
        let (code, answer) = service.put("/api/state", wrong).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{wrong}");
        assert!(answer["error"].is_string(), "{answer}");
    }
    fs::write(folder.path().join("broken"), "").unwrap();
    let (code, answer) = service.put("/api/state", r#"{"state":"off"}"#).await;
    assert_eq!(code, StatusCode::INTERNAL_SERVER_ERROR);
    let expected = "disable --now vswitcher.target: Unit is masked.";
    assert_eq!(answer["error"], expected);

    // Nobody knows whether it runs, so it is asked itself.
    fs::write(folder.path().join("is"), "").unwrap();
    fs::write(folder.path().join("by-hand"), "").unwrap();
    let status = service.get("/api/status").await;
    assert_eq!(
        (&status["state"], &status["health"]),
        (&json!("on"), &json!("warn"))
    );
    assert_eq!(status["problems"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn only_one_change_runs_and_it_ends_without_the_client() {
    let (service, folder) = switchable().await;
    let wait = folder.path().join("wait");
    fs::write(&wait, "").unwrap();
    let url = format!("{}/api/state", service.url);
    let first = service.http.put(url).body(r#"{"state":"off"}"#).send();
    let first = tokio::spawn(first);
    let end = Instant::now() + Duration::from_secs(10);
    while !folder.path().join("asked").exists() {
        assert!(Instant::now() < end, "systemctl was not asked");
        sleep(Duration::from_millis(10)).await;
    }
    first.abort();
    // The server hears that the client left before the next question.
    let _ = first.await;
    sleep(Duration::from_millis(100)).await;
    let (code, answer) = service.put("/api/state", r#"{"state":"on"}"#).await;
    assert_eq!(code, StatusCode::CONFLICT, "{answer}");
    assert!(answer["error"].is_string(), "{answer}");

    fs::remove_file(wait).unwrap();
    while service.get("/api/status").await["state"] != "off" {
        assert!(Instant::now() < end, "it is not off");
        sleep(Duration::from_millis(10)).await;
    }
    let end = Instant::now() + Duration::from_secs(10);
    while service.put("/api/state", r#"{"state":"on"}"#).await.0 != StatusCode::ACCEPTED {
        assert!(Instant::now() < end, "the change never ends");
        sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn the_settings_are_written_only_over_those_that_were_read() {
    let service = Service::new().await;
    let (mut config, tag) = service.config().await;
    assert_eq!(
        (&config["version"], &config["names"]["cam1"]),
        (&json!(1), &json!("Cam 1"))
    );
    config["names"]["cam1"] = json!("Ľavá");
    config["fadeMs"] = json!(700);
    config["ndi"]["program"]["on"] = json!(true);
    config["ndi"]["stage"] = json!({"name": "PODIUM", "show": "multiview", "on": false});

    let (code, answer) = service.put("/api/config", &config.to_string()).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(
        answer["error"].as_str().unwrap().contains("If-Match"),
        "{answer}"
    );
    let (code, _) = service.set_config(&config, "\"another\"").await;
    assert_eq!(code, StatusCode::PRECONDITION_FAILED);
    assert_eq!(service.config().await.1, tag);

    let (code, applied) = service.set_config(&config, &tag).await;
    assert_eq!((code, &applied), (StatusCode::OK, &config));
    let state = service.get("/api/v1/state").await;
    assert_eq!(state["sources"][0]["name"], "Ľavá");
    assert_eq!(state["fades"]["sourcesMs"], 700);
    assert_eq!(state["ndi"]["program"]["on"], true);
    assert_eq!(state["ndi"]["stage"]["name"], "PODIUM");

    let (now, new) = service.config().await;
    assert_eq!(now, config);
    assert_ne!(new, tag);
    let (code, _) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::PRECONDITION_FAILED);
}

/// What the page of vswitcher or a key changes between the reading and the writing must not be lost.
#[tokio::test]
async fn a_change_that_is_faster_than_the_writing_is_kept() {
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let own = simulator.unwrap().link;
    let (link, mut requests) = Link::new();
    let there = own.clone();
    let faster = tokio::spawn(async move {
        let mut count = 0;
        while let Some(request) = requests.recv().await {
            match request {
                Request::Ask {
                    ask: Ask::Settings,
                    reply,
                } => {
                    reply.send(&there.settings().await.unwrap());
                    count += 1;
                    // The second time it is read to be written.
                    if count == 2 {
                        let mut settings = there.settings().await.unwrap();
                        settings.fade_ms = 900;
                        there.set_settings(settings).await;
                    }
                }
                Request::Ask {
                    ask: Ask::Replace { read, commands },
                    reply,
                } => reply.send(&there.replace(*read, commands).await),
                Request::Watch { reply } => {
                    drop(reply.send(there.watch().await.unwrap()));
                }
                other => panic!("nobody needs {other:?}"),
            }
        }
    });
    let service = Service::with(about(), link).await;
    let (mut config, tag) = service.config().await;
    config["cgFadeMs"] = json!(100);
    let (code, answer) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::PRECONDITION_FAILED, "{answer}");
    let settings = own.settings().await.unwrap();
    assert_eq!((settings.fade_ms, settings.cg_fade_ms), (900, 500));

    let (mut config, tag) = service.config().await;
    config["cgFadeMs"] = json!(100);
    let (code, _) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::OK);
    let settings = own.settings().await.unwrap();
    assert_eq!((settings.fade_ms, settings.cg_fade_ms), (900, 100));
    faster.abort();
}

#[tokio::test]
async fn of_two_who_write_at_once_one_reads_again() {
    let service = Service::new().await;
    let (config, tag) = service.config().await;
    let mut other = config.clone();
    other["fadeMs"] = json!(100);
    let mut one = config;
    one["fadeMs"] = json!(200);
    let (one, other) = tokio::join!(
        service.set_config(&one, &tag),
        service.set_config(&other, &tag)
    );
    let mut codes = [one.0.as_u16(), other.0.as_u16()];
    codes.sort_unstable();
    assert_eq!(codes, [200, 412]);
}

#[tokio::test]
async fn wrong_settings_are_refused_with_the_reason() {
    let service = Service::new().await;
    let (config, tag) = service.config().await;
    let with = |key: &str, value: Value| {
        let mut config = config.clone();
        config[key] = value;
        config
    };
    // The camera of Moderatori has this name only in that scene.
    let nested = json!({"cam1": [{"source": "moderatori", "on": true}]});
    for (wrong, why) in [
        (with("version", json!(2)), "version"),
        (with("colour", json!("red")), "colour"),
        (
            with("fadeMs", json!("long")),
            "fadeMs: invalid type: string",
        ),
        (
            with("names", json!({"cam1": 1})),
            "names.cam1: invalid type",
        ),
        (with("cgFadeMs", json!(60_000)), "60000"),
        (with("programMbps", json!(121)), "121"),
        (with("moderatoriOver", json!("cam1")), "cam1"),
        (with("scenes", nested), "moderatori"),
    ] {
        let (code, answer) = service.set_config(&wrong, &tag).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{why}");
        assert!(answer["error"].as_str().unwrap().contains(why), "{answer}");
    }
    assert_eq!(service.config().await, (config, tag));

    // The engine ends in the middle of the change.
    let own = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let own = own.unwrap().link;
    let (link, mut requests) = Link::new();
    tokio::spawn(async move {
        while let Some(request) = requests.recv().await {
            match request {
                Request::Ask {
                    ask: Ask::Settings,
                    reply,
                } => reply.send(&own.settings().await.unwrap()),
                Request::Watch { reply } => drop(reply.send(own.watch().await.unwrap())),
                _ => {}
            }
        }
    });
    let service = Service::with(about(), link).await;
    let (config, tag) = service.config().await;
    let (code, answer) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE, "{answer}");

    let service = Service::with(about(), Link::new().0).await;
    for path in ["/api/config", "/api/schema", "/api/sources"] {
        let answer = service.http.get(format!("{}{path}", service.url)).send();
        let answer = answer.await.unwrap();
        assert_eq!(answer.status(), StatusCode::SERVICE_UNAVAILABLE, "{path}");
        let answer: Value = answer.json().await.unwrap();
        assert!(answer["error"].is_string(), "{answer}");
    }
}

/// Goes through the settings along the schema, and through every value to its end.
fn fits(config: &Value, schema: &Value, sources: &Value, at: &str) {
    let Some(parts) = config.as_object() else {
        let kind = match config {
            Value::String(_) => "string",
            Value::Bool(_) => "boolean",
            Value::Array(_) => "array",
            _ => "integer",
        };
        assert_eq!(schema["type"], kind, "{at}");
        if let Some(number) = config.as_i64().filter(|_| schema.get("const").is_none()) {
            let among = schema["minimum"].as_i64().unwrap()..=schema["maximum"].as_i64().unwrap();
            assert!(among.contains(&number), "{at}");
            assert!(schema["unit"].is_string(), "{at}");
        }
        if let Some(list) = schema["x-options"].as_str() {
            let mut choices = sources[list].as_array().unwrap().iter();
            let field = schema["x-option-value"].as_str().unwrap();
            assert!(
                choices.any(|choice| choice[field] == *config),
                "{at}: {config}"
            );
        }
        let is_seen = schema["readOnly"] != true;
        assert!(!is_seen || schema["title"].is_string(), "{at}");
        return;
    };
    assert_eq!(schema["type"], "object", "{at}");
    let named = schema["properties"].as_object();
    for (key, value) in parts {
        let schema = named
            .and_then(|all| all.get(key))
            .unwrap_or(&schema["additionalProperties"]);
        fits(value, schema, sources, &format!("{at}.{key}"));
    }
    for key in named.into_iter().flat_map(|all| all.keys()) {
        assert!(parts.contains_key(key), "{at}: there is no {key}");
    }
}

#[tokio::test]
async fn the_schema_describes_every_setting() {
    let service = Service::new().await;
    let schema = service.get("/api/schema").await;
    let sources = service.get("/api/sources").await;
    let (config, _) = service.config().await;
    fits(&config, &schema, &sources, "");
    let pages = &schema["properties"]["addresses"]["properties"];
    let page = pages["bible"]["properties"].as_object().unwrap();
    assert_eq!(page.keys().collect::<Vec<_>>(), ["address", "zoom"]);
    let titles = ["bible", "sp-program"].map(|id| &pages[id]["title"]);
    assert_eq!(titles, ["Bible", "SP-program"]);
    let ndi = pages["sp-program"]["properties"].as_object().unwrap();
    assert_eq!(ndi.keys().collect::<Vec<_>>(), ["address", "transparent"]);
    let cameras = schema["properties"]["cameras"]["properties"].as_object();
    assert_eq!(cameras.unwrap().len(), 7);
    assert_eq!(cameras.unwrap()["cam3"]["title"], "Cam 3");
    assert_eq!(sources["errors"], json!([]));
}

/// Without that dcontroller takes a copy with a source that was deleted since for one of another vswitcher, and puts
/// back nothing of it.
#[tokio::test]
async fn the_schema_takes_a_source_that_is_not_there_now() {
    let service = Service::new().await;
    let known = &service.get("/api/schema").await["properties"];
    let sources = service.get("/api/sources").await;
    let gone = json!({"address": "http://old/", "zoom": 100});
    let ndi = json!({"address": "OLD (PC)", "transparent": true});
    for (part, value) in [
        ("names", json!("Stará")),
        ("addresses", gone),
        ("addresses", ndi),
        ("cameras", json!({"zoom": 105})),
        (
            "ndi",
            json!({"name": "STARY", "show": "program", "on": true}),
        ),
    ] {
        let schema = &known[part]["additionalProperties"];
        assert!(schema.is_object(), "{part}");
        for (key, value) in value.as_object().into_iter().flatten() {
            fits(value, &schema["properties"][key], &sources, key);
        }
    }
}

/// dcontroller puts back what it has kept, and somebody may have deleted a source since. A copy from before the scenes
/// were in it does not say enough to make it again.
#[tokio::test]
async fn what_is_said_of_a_deleted_source_is_left_out() {
    let service = Service::new().await;
    let (before, tag) = service.config().await;
    let mut kept = before.clone();
    kept.as_object_mut().unwrap().remove("scenes").unwrap();
    kept["names"]["old"] = json!("Stará");
    kept["names"]["bible"] = json!("Biblia");
    kept["addresses"]["old"] = json!({"address": "http://old/", "zoom": 100});
    kept["cameras"]["cam9"] = json!({"zoom": 105});
    kept["moderatoriOver"] = json!("old");
    kept["recordWithProgram"] = json!(["cam9", "cam5"]);
    kept["buttons"] = json!(["cam1", "old", "cam2"]);
    let mut outputs = before["ndi"].clone();
    outputs["old"] = json!({"name": "STARY", "show": "old", "on": false});
    outputs["clean"] = json!({"name": "CISTY", "show": "multiview", "on": false});
    outputs["program"]["show"] = json!("old");
    outputs["program"]["name"] = json!("PGM 2");
    kept["ndi"] = outputs;
    let (code, answer) = service.set_config(&kept, &tag).await;
    assert_eq!(code, StatusCode::OK, "{answer}");
    let (now, _) = service.config().await;
    let mut wanted = before.clone();
    wanted["names"]["bible"] = json!("Biblia");
    wanted["recordWithProgram"] = json!(["cam5"]);
    wanted["buttons"] = json!(["cam1", "cam2"]);
    wanted["ndi"]["clean"] = json!({"name": "CISTY", "show": "multiview", "on": false});
    // Whoever takes it does not lose it.
    assert_eq!(wanted["ndi"]["program"]["show"], "program");
    wanted["ndi"]["program"]["name"] = json!("PGM 2");
    assert_eq!(now, wanted);
}

/// A map has a part for each of its names, so the source is the name of the only one.
#[tokio::test]
async fn the_stream_is_kept_with_the_other_settings() {
    let service = Service::new().await;
    let (without, _) = service.config().await;
    assert_eq!(without["stream"], json!({}));
    let status = json!({"status": "http://stream.example:8910/api/status"});
    let mut with = without.clone();
    with["stream"] = json!({"sp-program": status});
    assert_eq!(service.put_back(&with).await, with);
    let settings = service.get("/api/v1/settings").await;
    let wanted = json!({"source": "sp-program", "status": status["status"]});
    assert_eq!(settings["stream"], wanted);
    let schema = service.get("/api/schema").await;
    let sources = service.get("/api/sources").await;
    fits(&with, &schema, &sources, "");

    // A copy from before it does not say it, and one with a source that is gone cannot be put back.
    let mut old = without.clone();
    old.as_object_mut().unwrap().remove("stream");
    assert_eq!(service.put_back(&old).await, with);
    let mut gone = without.clone();
    gone["stream"] = json!({"old": status});
    assert_eq!(service.put_back(&gone).await, with);
    // One that says that there was none takes it away.
    assert_eq!(service.put_back(&without).await, without);

    let (_, tag) = service.config().await;
    for (wrong, why) in [
        (json!({"cam1": status, "cam2": status}), "only one source"),
        (
            json!({"cam1": {"status": "stream"}}),
            "is not a web address",
        ),
        (json!({"cam1": {}}), "stream.cam1: missing field `status`"),
    ] {
        let mut config = without.clone();
        config["stream"] = wrong;
        let (code, answer) = service.set_config(&config, &tag).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{why}");
        assert!(answer["error"].as_str().unwrap().contains(why), "{answer}");
    }
    assert_eq!(service.config().await.0, without);
}

impl Service {
    async fn change(&self, method: Method, path: &str, body: Value) {
        let url = format!("{}/api/v1/{path}", self.url);
        let answer = self.http.request(method, url).json(&body).send();
        let answer = answer.await.unwrap();
        let code = answer.status();
        assert_eq!(
            code,
            StatusCode::OK,
            "{path}: {}",
            answer.text().await.unwrap()
        );
    }

    /// Puts it back over what is there now.
    async fn put_back(&self, kept: &Value) -> Value {
        let (_, tag) = self.config().await;
        let (code, answer) = self.set_config(kept, &tag).await;
        assert_eq!(code, StatusCode::OK, "{answer}");
        self.config().await.0
    }

    /// A scene that was added, with a page and an NDI source that were added.
    async fn with_guests(&self) {
        let page = json!({"kind": "page", "name": "Hodiny", "address": "http://clock.example/", "zoom": 150});
        let ndi = json!({"kind": "ndi", "name": "Plátno", "address": "WALL (PC)"});
        self.change(Method::PUT, "sources/clock", page).await;
        self.change(Method::PUT, "sources/wall", ndi).await;
        let items = json!([
            {"source": "cam2", "on": true},
            {"source": "clock", "on": false},
            {"source": "cg", "on": true},
            {"source": "wall", "on": true},
        ]);
        let guests = json!({"name": "Hostia", "items": items});
        self.change(Method::PUT, "scenes/guests", guests).await;
    }
}

/// A strih with a new disk gets everything back at once.
#[tokio::test]
async fn an_empty_vswitcher_gets_the_scenes_and_the_sources_back() {
    let old = Service::new().await;
    old.with_guests().await;
    let over = json!({"items": [{"source": "cam4", "on": true}, {"source": "wall", "on": true}]});
    old.change(Method::PUT, "scenes/moderatori", over).await;
    let cg =
        json!({"items": [{"source": "wall", "on": false}, {"source": "presenter", "on": true}]});
    old.change(Method::PUT, "scenes/cg", cg).await;
    old.change(Method::DELETE, "scenes/bible", json!({})).await;
    let (kept, _) = old.config().await;
    assert_eq!(
        kept["scenes"]["guests"][1],
        json!({"source": "clock", "on": false})
    );
    assert_eq!(kept["scenes"]["cg"][0], json!({"source": "wall"}));
    assert_eq!(kept["moderatoriOver"], "wall");
    for (list, id) in [("pages", "clock"), ("ndiSources", "wall")] {
        assert!(kept[list].as_array().unwrap().contains(&json!(id)), "{id}");
    }

    let new = Service::new().await;
    let now = new.put_back(&kept).await;
    let schema = new.get("/api/schema").await;
    fits(&now, &schema, &new.get("/api/sources").await, "");
    // Nothing is deleted: that the page has no scene of its own is not said there.
    let mut wanted = kept.clone();
    wanted["scenes"]["bible"] = now["scenes"]["bible"].clone();
    assert_eq!(now, wanted);
    let state = new.get("/api/v1/state").await;
    let sources = state["sources"].as_array().unwrap().iter();
    let made = sources.filter(|s| ["clock", "wall", "guests"].contains(&s["id"].as_str().unwrap()));
    let made: Vec<_> = made.map(|s| (&s["id"], &s["kind"], &s["name"])).collect();
    assert_eq!(
        json!(made),
        json!([
            ["clock", "page", "Hodiny"],
            ["wall", "ndi", "Plátno"],
            ["guests", "composition", "Hostia"]
        ])
    );
    // CG is switched by nobody: it was off here. And no other camera is in Moderatori.
    assert_eq!(state["cg"]["presenter"]["state"], "off");
    let items = json!([{"source": "cam3", "on": true}, {"source": "wall", "on": true}]);
    assert_eq!(state["scenes"]["moderatori"], items);
    // And once more, with nothing to change.
    assert_eq!(new.put_back(&kept).await, wanted);
}

/// Six of them are the most that can lie over each other, and what is there now counts too.
#[tokio::test]
async fn what_is_there_now_does_not_stand_in_the_way() {
    let service = Service::new().await;
    service.with_guests().await;
    let full = json!({"items": [
        {"source": "bible", "on": true}, {"source": "ableset", "on": true}, {"source": "clock", "on": true},
        {"source": "wall", "on": true}, {"source": "cg", "on": true},
    ]});
    service.change(Method::PUT, "scenes/guests", full).await;
    let (mut kept, _) = service.config().await;
    kept["scenes"]["guests"] =
        json!([{"source": "cam1", "on": true}, {"source": "cg", "on": true}]);
    let cg = ["bible", "ableset", "clock", "wall", "presenter"];
    kept["scenes"]["cg"] = cg.map(|id| json!({"source": id})).to_vec().into();
    assert_eq!(service.put_back(&kept).await, kept);
}

#[tokio::test]
async fn what_somebody_has_added_since_stays_and_an_old_copy_makes_nothing() {
    let service = Service::new().await;
    let (kept, _) = service.config().await;
    service.with_guests().await;
    let (with_guests, _) = service.config().await;
    // It has every scene but the new one.
    assert_eq!(service.put_back(&kept).await, with_guests);

    // From before the scenes were in it. dcontroller fills in what the copy does not have with what is there now.
    let mut old = with_guests.clone();
    let without = ["scenes", "pages", "ndiSources"];
    for key in without {
        old.as_object_mut().unwrap().remove(key);
    }
    old["names"]["gone"] = json!("Preč");
    old["addresses"]["gone"] = json!({"address": "http://gone/", "zoom": 100});
    assert_eq!(service.put_back(&old).await, with_guests);
    for key in without {
        old[key] = with_guests[key].clone();
    }
    assert_eq!(service.put_back(&old).await, with_guests);
    // A camera is never made.
    let mut other = with_guests.clone();
    other["names"]["cam9"] = json!("Cam 9");
    other["cameras"]["cam9"] = json!({"zoom": 100});
    other["scenes"]["cam9"] = json!([{"source": "cam9", "on": true}]);
    let items = other["scenes"]["cam1"].as_array_mut().unwrap();
    items.push(json!({"source": "cam9", "on": true}));
    assert_eq!(service.put_back(&other).await, with_guests);
}

/// The operator chooses the camera in Moderatori with a button, while it is on air too. That is no setting.
#[tokio::test]
async fn the_camera_in_moderatori_stays_when_settings_are_put_back() {
    let service = Service::new().await;
    let (kept, tag) = service.config().await;
    let first = json!([{"source": "moderatori"}, {"source": "moderatori-page", "on": true}]);
    assert_eq!(kept["scenes"]["moderatori"], first);
    let program = json!({"source": "moderatori", "kind": "cut"});
    service.change(Method::POST, "program", program).await;
    let camera = json!({"camera": "cam4"});
    service.change(Method::POST, "moderatori", camera).await;
    // Who has the settings open can still save them.
    assert_eq!(service.config().await, (kept.clone(), tag));
    let mut other = kept.clone();
    other["scenes"]["moderatori"] = json!([
        {"source": "cam4", "on": false}, {"source": "moderatori"}, {"source": "bible", "on": true}
    ]);
    service.put_back(&other).await;
    let state = service.get("/api/v1/state").await;
    let items = json!([{"source": "cam4", "on": true}, {"source": "bible", "on": true}]);
    assert_eq!(state["scenes"]["moderatori"], items);
    assert_eq!(state["tally"]["program"], json!(["cam4"]));
    // Somebody has taken it out meanwhile, and the copy has one there.
    let empty = json!({"items": []});
    service
        .change(Method::PUT, "scenes/moderatori", empty)
        .await;
    assert_eq!(service.put_back(&kept).await, kept);
    let state = service.get("/api/v1/state").await;
    assert_eq!(state["moderatori"]["camera"], "cam4");
}

/// The titles are on air while the settings are put back.
#[tokio::test]
async fn what_is_on_in_cg_stays_on_all_the_time() {
    let service = Service::new().await;
    let on = json!({"on": true, "fadeMs": 0});
    service.change(Method::POST, "cg/presenter", on).await;
    let (mut kept, _) = service.config().await;
    let layers = kept["scenes"]["cg"].as_array_mut().unwrap();
    layers.reverse();
    kept["scenes"]["bible"] = json!([{"source": "bible", "on": true}]);
    // Long enough to be seen, if it began to fade.
    kept["cgFadeMs"] = json!(5000);
    assert_eq!(service.put_back(&kept).await, kept);
    let state = service.get("/api/v1/state").await;
    assert_eq!(state["cg"]["presenter"]["state"], "on");
    assert_eq!(state["cg"]["sp-program"]["state"], "off");
}

/// Somebody has deleted a source and made another one with the same id.
#[tokio::test]
async fn what_is_said_of_a_source_that_is_of_another_kind_now_is_left_out() {
    let service = Service::new().await;
    service.with_guests().await;
    let studio = json!({"name": "Štúdio", "items": [{"source": "cam2", "on": true}]});
    service.change(Method::PUT, "scenes/studio", studio).await;
    let (mut kept, tag) = service.config().await;
    let output = kept["ndi"].as_object().unwrap().keys().next().unwrap();
    let output = output.clone();
    let shown = kept["ndi"][&output]["show"].clone();
    kept["ndi"][&output]["show"] = json!("wall");
    let (code, answer) = service.set_config(&kept, &tag).await;
    assert_eq!(code, StatusCode::OK, "{answer}");
    let mut other = kept.clone();
    other["ndi"][&output]["show"] = shown;
    service.put_back(&other).await;

    for gone in [
        "scenes/guests",
        "scenes/studio",
        "sources/wall",
        "sources/clock",
    ] {
        service.change(Method::DELETE, gone, json!({})).await;
    }
    let wall = json!({"name": "Stena", "items": [{"source": "cam5", "on": true}]});
    service.change(Method::PUT, "scenes/wall", wall).await;
    let clock = json!({"kind": "ndi", "name": "Čas", "address": "CLOCK (PC)"});
    service.change(Method::PUT, "sources/clock", clock).await;
    let studio = json!({"kind": "page", "name": "Web", "address": "http://studio.example/"});
    service.change(Method::PUT, "sources/studio", studio).await;
    let program = json!({"source": "studio", "kind": "cut"});
    service.change(Method::POST, "program", program).await;

    let (before, _) = service.config().await;
    let now = service.put_back(&kept).await;
    for (part, id) in [
        ("names", "wall"),
        ("names", "clock"),
        ("names", "studio"),
        ("addresses", "clock"),
        ("addresses", "studio"),
        ("scenes", "wall"),
        ("scenes", "studio"),
        ("ndi", &output),
    ] {
        assert_eq!(now[part][id], before[part][id], "{part} {id}");
    }
    let guests = json!([{"source": "cam2", "on": true}, {"source": "cg", "on": true}]);
    assert_eq!(now["scenes"]["guests"], guests);
    // An older copy does not say what kind it was, but it has a size only for a page.
    let mut old = kept.clone();
    for key in ["scenes", "pages", "ndiSources"] {
        old[key] = now[key].clone();
    }
    // Whose name it has, a page or a scene, it does not say.
    let mut wanted = now.clone();
    wanted["names"]["studio"] = json!("Štúdio");
    assert_eq!(service.put_back(&old).await, wanted);

    // dcontroller sends only what the schema knows, and else puts back nothing at all.
    let schema = service.get("/api/schema").await;
    let known = &schema["properties"]["addresses"]["properties"];
    let zoom = &known["clock"]["additionalProperties"];
    fits(&json!(150), zoom, &json!({}), "zoom");
    let transparent = &known["studio"]["additionalProperties"];
    fits(&json!(true), transparent, &json!({}), "transparent");
}

/// Its cameras belong to the box, and a scene can have any name.
#[tokio::test]
async fn a_camera_and_a_scene_with_the_same_id_are_not_taken_for_each_other() {
    let service = Service::new().await;
    service.with_guests().await;
    let (mut kept, _) = service.config().await;
    kept["fadeMs"] = json!(700);
    // The box had one camera more, and the last one of now was a scene.
    kept["names"]["cam8"] = json!("Cam 8");
    kept["cameras"]["cam8"] = json!({"zoom": 100});
    kept["scenes"]["cam8"] = json!([{"source": "cam8", "on": true}]);
    kept["scenes"]["guests"] =
        json!([{"source": "cam8", "on": true}, {"source": "cam2", "on": true}]);
    kept["names"]["cam7"] = json!("Zbor");
    kept["cameras"].as_object_mut().unwrap().remove("cam7");
    kept["scenes"]["cam7"] = json!([{"source": "cam3", "on": true}]);
    let hall = json!({"name": "Sála", "items": [{"source": "cam5", "on": true}]});
    service.change(Method::PUT, "scenes/cam8", hall).await;
    let program = json!({"source": "cam7", "kind": "cut"});
    service.change(Method::POST, "program", program).await;

    let (mut wanted, _) = service.config().await;
    wanted["fadeMs"] = json!(700);
    wanted["scenes"]["guests"] = json!([{"source": "cam2", "on": true}]);
    assert_eq!(service.put_back(&kept).await, wanted);
    let state = service.get("/api/v1/state").await;
    assert_eq!(state["tally"]["program"], json!(["cam7"]));
}

/// dcontroller fills in the scenes and the lists that a copy from before 1.7.0 does not have with those of now. What
/// else is in it is as old as it is, and says nothing about them.
#[tokio::test]
async fn an_old_copy_takes_nothing_out_of_a_scene() {
    let service = Service::new().await;
    service.with_guests().await;
    let (mut old, _) = service.config().await;
    // From before this camera was there.
    for part in ["names", "cameras"] {
        old[part].as_object_mut().unwrap().remove("cam7").unwrap();
    }
    for gone in ["scenes/guests", "sources/clock", "sources/wall"] {
        service.change(Method::DELETE, gone, json!({})).await;
    }
    // Each is of the other kind now.
    let clock = json!({"kind": "ndi", "name": "Čas", "address": "CLOCK (PC)"});
    service.change(Method::PUT, "sources/clock", clock).await;
    let wall = json!({"kind": "page", "name": "Stena", "address": "http://wall.example/"});
    service.change(Method::PUT, "sources/wall", wall).await;
    // It has a scene of its own, as the page `bible` has.
    let own = json!({"items": [{"source": "clock", "on": true}]});
    service.change(Method::PUT, "scenes/clock", own).await;
    let items = ["cam7", "bible", "clock", "wall"];
    let items = items.map(|id| json!({"source": id, "on": true}));
    let guests = json!({"name": "Hostia", "items": items});
    service.change(Method::PUT, "scenes/guests", guests).await;
    let program = json!({"source": "guests", "kind": "cut"});
    service.change(Method::POST, "program", program).await;

    let (before, _) = service.config().await;
    for key in ["scenes", "pages", "ndiSources"] {
        old[key] = before[key].clone();
    }
    assert_eq!(service.put_back(&old).await, before);
    // Whoever writes the settings may leave these out, and change a scene too.
    let mut without = before.clone();
    without["scenes"]["cam1"] = json!([{"source": "cam1", "on": true}]);
    let mut wanted = without.clone();
    without["addresses"] = json!({});
    assert_eq!(service.put_back(&without).await, wanted);
    without["addresses"] = before["addresses"].clone();
    for (n, key) in ["cameras", "pages", "ndiSources"].into_iter().enumerate() {
        without.as_object_mut().unwrap().remove(key).unwrap();
        let on = json!([{"source": "cam1", "on": n % 2 == 0}]);
        without["scenes"]["cam1"] = on.clone();
        wanted["scenes"]["cam1"] = on;
        assert_eq!(service.put_back(&without).await, wanted, "{key}");
    }
    let state = service.get("/api/v1/state").await;
    assert_eq!(state["tally"]["program"], json!(["cam7"]));
}

/// dcontroller reads the settings back, and says so when they are not those that it has put there.
#[tokio::test]
async fn a_source_that_is_made_again_is_where_it_was() {
    let service = Service::new().await;
    service.with_guests().await;
    let page = json!({"kind": "page", "name": "Druhá", "address": "http://second.example/"});
    service.change(Method::PUT, "sources/second", page).await;
    let ndi = json!({"kind": "ndi", "name": "Tretí", "address": "THIRD (PC)"});
    service.change(Method::PUT, "sources/third", ndi).await;
    let (kept, _) = service.config().await;
    for gone in ["scenes/guests", "sources/clock", "sources/wall"] {
        service.change(Method::DELETE, gone, json!({})).await;
    }
    assert_eq!(service.put_back(&kept).await, kept);
}

/// The source over the camera in Moderatori is said twice, and only one of the two was changed.
#[tokio::test]
async fn either_way_to_change_moderatori_counts() {
    let service = Service::new().await;
    let (mut config, _) = service.config().await;
    assert_eq!(config["moderatoriOver"], "moderatori-page");
    config["moderatoriOver"] = json!("bible");
    let mut config = service.put_back(&config).await;
    let bible = json!({"source": "bible", "on": true});
    assert_eq!(
        config["scenes"]["moderatori"].as_array().unwrap().last(),
        Some(&bible)
    );
    let ableset = json!({"source": "ableset", "on": true});
    *config["scenes"]["moderatori"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap() = ableset;
    assert_eq!(service.put_back(&config).await["moderatoriOver"], "ableset");
}

/// People can take everything that lies over the camera out of Moderatori.
#[tokio::test]
async fn the_settings_fit_the_schema_also_when_nothing_lies_over_the_camera() {
    let service = Service::new().await;
    let address = format!("{}/api/v1/scenes/moderatori/moderatori-page", service.url);
    let gone = service.http.delete(address).send().await.unwrap();
    assert_eq!(gone.status(), StatusCode::OK);
    let (config, tag) = service.config().await;
    assert_eq!(config.get("moderatoriOver"), None);
    let mut schema = service.get("/api/schema").await;
    let known = schema["properties"].as_object_mut().unwrap();
    assert!(known.remove("moderatoriOver").is_some());
    fits(&config, &schema, &service.get("/api/sources").await, "");
    let (code, answer) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::OK, "{answer}");
    assert_eq!(service.config().await.0, config);
}

/// dcontroller keeps settings from an older vswitcher, which knew nothing of transparency.
#[tokio::test]
async fn the_camera_is_seen_under_an_ndi_source_until_it_is_told_otherwise() {
    let service = Service::new().await;
    let (mut config, tag) = service.config().await;
    let own = |config: &Value| config["addresses"]["sp-program"]["transparent"].clone();
    assert_eq!(own(&config), true);
    config["addresses"]["sp-program"]["transparent"] = false.into();
    let (code, answer) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::OK, "{answer}");
    let (mut config, tag) = service.config().await;
    assert_eq!(own(&config), false);
    let source = config["addresses"]["sp-program"].as_object_mut().unwrap();
    source.remove("transparent").unwrap();
    let (code, answer) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::OK, "{answer}");
    assert_eq!(own(&service.config().await.0), false);
}

/// dcontroller keeps settings from an older vswitcher, which knew nothing of the zooms of cameras.
#[tokio::test]
async fn settings_without_cameras_leave_their_zooms() {
    let service = Service::new().await;
    let (mut config, tag) = service.config().await;
    config["cameras"]["cam1"]["zoom"] = 130.into();
    let (code, answer) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::OK, "{answer}");
    let (mut config, tag) = service.config().await;
    config.as_object_mut().unwrap().remove("cameras").unwrap();
    let (code, answer) = service.set_config(&config, &tag).await;
    assert_eq!(code, StatusCode::OK, "{answer}");
    let (after, _) = service.config().await;
    assert_eq!(after["cameras"]["cam1"], json!({"zoom": 130}));
}
