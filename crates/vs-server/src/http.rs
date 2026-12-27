use aide::axum::ApiRouter;
use aide::axum::routing::{get_with, post_with, put_with};
use aide::transform::TransformOperation;
use axum::extract::{DefaultBodyLimit, State as Shared};
use axum::http::StatusCode;
use axum::middleware::from_fn;
use axum::{Json, Router};
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::task::{JoinError, spawn_blocking};
use tracing::{info, warn};
use vs_api::*;
use vs_core::LutTable;
use vs_look::{Cube, CubeError};

use crate::page;
use crate::reply::{Answer, Body, OneLine, Place, Read, Who};
use crate::{App, docs, live, origin, rig, ws};

#[derive(Deserialize, JsonSchema)]
struct LayerPlace {
    /// The source in CG.
    layer: SourceId,
}

#[derive(Deserialize, JsonSchema)]
struct SourcePlace {
    id: SourceId,
}

#[derive(Deserialize, JsonSchema)]
struct ItemPlace {
    id: SourceId,
    /// The source in the scene.
    source: SourceId,
}

/// What is left out stays.
#[derive(Deserialize, JsonSchema)]
struct ItemBody {
    on: Option<Switch>,
    /// One place higher or lower.
    #[serde(rename = "move")]
    step: Option<Step>,
}

#[derive(Deserialize, JsonSchema)]
struct NewItemBody {
    /// Left out, it is on, but in the scene `cg` off.
    on: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
struct OutputPlace {
    output: String,
}

#[derive(Deserialize, JsonSchema)]
struct LutPlace {
    id: String,
}

#[derive(Deserialize, JsonSchema)]
struct ViewPlace {
    view: ViewId,
}

#[derive(Deserialize, JsonSchema)]
struct OnBody {
    on: Switch,
}

/// The longest body with a LUT, in bytes. The file of the biggest one has eight million or so.
const LONGEST_LUT: usize = 16 << 20;

type Op<'a> = TransformOperation<'a>;

fn about(tag: &'static str, summary: &'static str) -> impl FnOnce(Op<'_>) -> Op<'_> {
    move |op| op.tag(tag).summary(summary)
}

pub(crate) fn routes(app: App) -> Router {
    let mut description = docs::description(&app.about.version);
    let v1 = ApiRouter::new()
        .api_route(
            "/state",
            get_with(state, about("State", "The whole state of vswitcher")),
        )
        .api_route(
            "/cameras",
            get_with(
                cameras,
                about("State", "How the pictures of the cameras come"),
            ),
        )
        .api_route(
            "/performance",
            get_with(performance, about("State", "Whether vswitcher keeps up")),
        )
        .api_route(
            "/sound",
            get_with(sound, about("State", "How the sound of the program comes")),
        )
        .api_route(
            "/ws",
            get_with(ws::upgrade, |op| {
                about("State", "WebSocket: the state, every change, commands")(op)
                    .description(docs::WEBSOCKET)
            }),
        )
        .api_route(
            "/preview",
            post_with(preview, about("Commands", "Puts a source in preview")),
        )
        .api_route(
            "/take",
            post_with(take, about("Commands", "Changes preview to program")),
        )
        .api_route(
            "/program",
            post_with(
                program,
                about("Commands", "Puts a source straight to program"),
            ),
        )
        .api_route(
            "/cg/{layer}",
            post_with(cg, about("Commands", "Turns a layer of CG on or off")),
        )
        .api_route(
            "/moderatori",
            post_with(
                moderatori,
                about("Commands", "Chooses the camera in Moderatori"),
            ),
        )
        .api_route(
            "/grading",
            post_with(
                grading,
                about("Commands", "Chooses the picture for shading"),
            ),
        )
        .api_route(
            "/crew",
            post_with(
                crew,
                about("Commands", "Sets the picture for the cameramen"),
            ),
        )
        .api_route(
            "/measurement-code",
            post_with(
                measurement_code,
                about(
                    "Commands",
                    "Puts a code for measuring over the program, for tests",
                ),
            ),
        )
        .api_route(
            "/recording",
            post_with(
                recording,
                about("Commands", "Starts or stops the recording of the program"),
            ),
        )
        .api_route(
            "/recording/{id}",
            post_with(
                camera_recording,
                about("Commands", "Starts or stops the recording of a camera"),
            ),
        )
        .api_route(
            "/outputs/{output}",
            post_with(
                output,
                about("Commands", "Chooses what an output to a screen shows"),
            ),
        )
        .api_route(
            "/ndi/{output}",
            post_with(ndi, about("Commands", "Turns an output over NDI on or off")),
        )
        .api_route(
            "/scenes/{id}",
            put_with(
                set_scene,
                about("Settings", "Says what is in a scene, or adds one"),
            )
            .delete_with(delete_scene, about("Settings", "Deletes a scene")),
        )
        .api_route(
            "/scenes/{id}/{source}",
            post_with(
                switch_item,
                about(
                    "Commands",
                    "Switches a source in a scene on or off, or moves it",
                ),
            )
            .put_with(
                add_item,
                about("Settings", "Puts a source over the others in a scene"),
            )
            .delete_with(
                delete_item,
                about("Settings", "Takes a source out of a scene"),
            ),
        )
        .api_route(
            "/sources/{id}",
            put_with(
                set_source,
                about(
                    "Settings",
                    "Changes a source, or adds a page or an NDI source",
                ),
            )
            .delete_with(
                delete_source,
                about("Settings", "Deletes a page or an NDI source"),
            ),
        )
        .api_route(
            "/sources/{id}/reload",
            post_with(reload, about("Commands", "Loads a web page again")),
        )
        .api_route(
            "/luts/{id}",
            put_with(
                set_lut,
                about("Settings", "Changes an own LUT, or adds one from a file"),
            )
            .layer(DefaultBodyLimit::max(LONGEST_LUT))
            .delete_with(delete_lut, about("Settings", "Deletes an own LUT")),
        )
        .api_route(
            "/views/{view}",
            get_with(view, about("Settings", "How a view is put together"))
                .put_with(set_view, about("Settings", "Changes a view")),
        )
        .api_route(
            "/views/multiview/live",
            get_with(live::multiview, |op| {
                about("State", "WebSocket: the live picture of the multiview")(op)
                    .description(docs::LIVE)
            }),
        )
        .api_route(
            "/views/{view}/false-color",
            post_with(
                false_color,
                about("Commands", "Shows a field in false colour, or as it is"),
            ),
        )
        .api_route(
            "/views/{view}/field",
            post_with(
                field,
                about("Commands", "Chooses what a field of a view shows"),
            ),
        )
        .api_route(
            "/views/{view}/divide",
            post_with(
                divide,
                about(
                    "Commands",
                    "Divides an area of a view into other columns and rows",
                ),
            ),
        )
        .api_route(
            "/settings",
            get_with(settings, about("Settings", "Names and lengths of fades"))
                .put_with(set_settings, about("Settings", "Changes the settings")),
        );
    let api = ApiRouter::new().nest("/api/v1", v1).api_route(
        "/api/status",
        get_with(rig::status, about("State", "What runs here and how it is")),
    );
    let api = api.finish_api_with(&mut description, docs::finish);
    api.merge(docs::routes(&description))
        .merge(rig::routes())
        .merge(page::routes(app.about.page))
        .method_not_allowed_fallback(wrong_method)
        .layer(from_fn(origin::guard))
        .with_state(app)
}

pub(crate) async fn nothing() -> Answer {
    Failed::new(ErrorCode::NotFound, "nothing is at this address").into()
}

async fn wrong_method() -> (StatusCode, Json<Failed>) {
    let text = "this address is asked with another method";
    let failed = Failed::new(ErrorCode::BadRequest, text);
    (StatusCode::METHOD_NOT_ALLOWED, Json(failed))
}

async fn cameras(Shared(app): Shared<App>) -> Read<Vec<Reception>> {
    Read(app.link.cameras().await)
}

async fn performance(Shared(app): Shared<App>) -> Read<Performance> {
    Read(app.link.performance().await)
}

async fn sound(Shared(app): Shared<App>) -> Read<CountedSound> {
    Read(app.link.sound().await)
}

async fn state(Shared(app): Shared<App>) -> Read<State> {
    Read(app.link.watch().await.map(|w| w.state))
}

/// Passes a command on and keeps who sent it in the log.
pub(crate) async fn run(app: &App, who: &Who, command: Command) -> Outcome {
    let link = app.link.clone();
    // It comes every second. What it changes can be seen in the state.
    if let Command::Recorder(_) = command {
        return link.command(command).await;
    }
    let said = format!("{command:?}");
    to_the_end(who, said, async move { link.command(command).await }).await
}

/// Waits for vswitcher and keeps who asked in the log, also when the client leaves before that.
async fn to_the_end(
    who: &Who,
    said: String,
    asked: impl Future<Output = Outcome> + Send + 'static,
) -> Outcome {
    let who = who.clone();
    let work = tokio::spawn(async move {
        let outcome = asked.await;
        note(&who, &said, &outcome);
        outcome
    });
    work.await.unwrap_or_else(broken)
}

/// The work did not get to its end.
fn broken(e: JoinError) -> Outcome {
    Outcome::Failed(Failed::new(ErrorCode::Unavailable, e.to_string()))
}

fn note(who: &Who, what: &str, outcome: &Outcome) {
    match outcome {
        Outcome::Done(done) => info!(client = %who, rev = done.rev, "{what}"),
        Outcome::Failed(f) => {
            let message = OneLine(&f.error.message);
            warn!(client = %who, code = ?f.error.code, "{what}: {message}");
        }
    }
}

async fn preview(Shared(app): Shared<App>, who: Who, Body(a): Body<PreviewArgs>) -> Answer {
    Answer(run(&app, &who, Command::Preview(a)).await)
}

async fn take(Shared(app): Shared<App>, who: Who, Body(a): Body<TakeArgs>) -> Answer {
    Answer(run(&app, &who, Command::Take(a)).await)
}

async fn program(Shared(app): Shared<App>, who: Who, Body(a): Body<ProgramArgs>) -> Answer {
    Answer(run(&app, &who, Command::Program(a)).await)
}

async fn cg(
    Shared(app): Shared<App>,
    who: Who,
    Place(LayerPlace { layer }): Place<LayerPlace>,
    Body(CgBody { on, fade_ms }): Body<CgBody>,
) -> Answer {
    let command = Command::Cg(CgArgs { layer, on, fade_ms });
    Answer(run(&app, &who, command).await)
}

async fn moderatori(Shared(app): Shared<App>, who: Who, Body(a): Body<ModeratoriArgs>) -> Answer {
    Answer(run(&app, &who, Command::Moderatori(a)).await)
}

async fn grading(Shared(app): Shared<App>, who: Who, Body(a): Body<GradingArgs>) -> Answer {
    Answer(run(&app, &who, Command::Grading(a)).await)
}

async fn crew(Shared(app): Shared<App>, who: Who, Body(a): Body<CrewArgs>) -> Answer {
    Answer(run(&app, &who, Command::Crew(a)).await)
}

async fn measurement_code(
    Shared(app): Shared<App>,
    who: Who,
    Body(a): Body<MeasurementCodeArgs>,
) -> Answer {
    Answer(run(&app, &who, Command::MeasurementCode(a)).await)
}

async fn recording(Shared(app): Shared<App>, who: Who, Body(a): Body<RecordingArgs>) -> Answer {
    Answer(run(&app, &who, Command::Recording(a)).await)
}

async fn camera_recording(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
    Body(RecordingArgs { active }): Body<RecordingArgs>,
) -> Answer {
    let command = Command::CameraRecording(CameraRecordingArgs { source: id, active });
    Answer(run(&app, &who, command).await)
}

async fn output(
    Shared(app): Shared<App>,
    who: Who,
    Place(OutputPlace { output }): Place<OutputPlace>,
    Body(Output { show }): Body<Output>,
) -> Answer {
    let command = Command::Output(OutputArgs { output, show });
    Answer(run(&app, &who, command).await)
}

async fn set_scene(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
    Body(SceneBody { name, items, new }): Body<SceneBody>,
) -> Answer {
    let scene = SceneArgs {
        scene: id,
        name,
        items,
        new,
    };
    Answer(run(&app, &who, Command::Scene(scene)).await)
}

async fn delete_scene(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
) -> Answer {
    let command = Command::DeleteScene(DeleteSceneArgs { scene: id });
    Answer(run(&app, &who, command).await)
}

async fn switch_item(
    Shared(app): Shared<App>,
    who: Who,
    Place(ItemPlace { id, source }): Place<ItemPlace>,
    Body(ItemBody { on, step }): Body<ItemBody>,
) -> Answer {
    let item = SceneItemArgs {
        scene: id,
        source,
        on,
        step,
    };
    Answer(run(&app, &who, Command::SceneItem(item)).await)
}

async fn add_item(
    Shared(app): Shared<App>,
    who: Who,
    Place(ItemPlace { id, source }): Place<ItemPlace>,
    Body(NewItemBody { on }): Body<NewItemBody>,
) -> Answer {
    let item = AddSceneItemArgs {
        scene: id,
        source,
        on,
    };
    Answer(run(&app, &who, Command::AddSceneItem(item)).await)
}

async fn delete_item(
    Shared(app): Shared<App>,
    who: Who,
    Place(ItemPlace { id, source }): Place<ItemPlace>,
) -> Answer {
    let item = DeleteSceneItemArgs { scene: id, source };
    Answer(run(&app, &who, Command::DeleteSceneItem(item)).await)
}

async fn set_source(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
    Body(change): Body<SourceChange>,
) -> Answer {
    let command = Command::Source(SourceArgs { source: id, change });
    Answer(run(&app, &who, command).await)
}

async fn delete_source(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
) -> Answer {
    let command = Command::DeleteSource(DeleteSourceArgs { source: id });
    Answer(run(&app, &who, command).await)
}

async fn ndi(
    Shared(app): Shared<App>,
    who: Who,
    Place(OutputPlace { output }): Place<OutputPlace>,
    Body(OnBody { on }): Body<OnBody>,
) -> Answer {
    let command = Command::Ndi(NdiArgs { output, on });
    Answer(run(&app, &who, command).await)
}

async fn reload(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
) -> Answer {
    Answer(run(&app, &who, Command::Reload(ReloadArgs { source: id })).await)
}

async fn view(
    Shared(app): Shared<App>,
    Place(ViewPlace { view }): Place<ViewPlace>,
) -> Read<Layout> {
    let found = app.link.watch().await.and_then(|mut w| {
        let none = || Failed::new(ErrorCode::NotFound, "vswitcher has no such layout");
        w.state.views.remove(&view).ok_or_else(none)
    });
    Read(found)
}

async fn set_view(
    Shared(app): Shared<App>,
    who: Who,
    Place(ViewPlace { view }): Place<ViewPlace>,
    Body(layout): Body<Layout>,
) -> Answer {
    let said = format!("layout of {view:?}");
    let asked = async move { app.link.set_view(view, layout).await };
    Answer(to_the_end(&who, said, asked).await)
}

/// The file is read here, so that whoever makes the pictures gets only the finished table. It can come over a slow
/// Wi-Fi.
async fn set_lut(
    Shared(app): Shared<App>,
    who: Who,
    Place(LutPlace { id }): Place<LutPlace>,
    Body(LutBody { name, text, new }): Body<LutBody, 30>,
) -> Answer {
    // Before it gets into the log, and into a question that would be too long for vswitcher.
    if name.chars().count() > LONGEST_NAME {
        let text = format!("the name of a LUT has up to {LONGEST_NAME} letters");
        return Failed::new(ErrorCode::BadRequest, text).into();
    }
    let said = format!("LUT {id:?} {name:?}");
    let asked = async move {
        let read = spawn_blocking(move || {
            let cube = Cube::read(&text)?;
            Ok::<_, CubeError>((cube.points(), LutTable::of(|colour| cube.colour(colour))))
        });
        let (points, table) = match read.await {
            Ok(Ok(read)) => read,
            Ok(Err(e)) => {
                return Outcome::Failed(Failed::new(ErrorCode::BadRequest, e.to_string()));
            }
            Err(e) => return broken(e),
        };
        let points = points as u32;
        let lut = Lut { id, name, points };
        app.link.set_lut(lut, table, new).await
    };
    Answer(to_the_end(&who, said, asked).await)
}

async fn delete_lut(
    Shared(app): Shared<App>,
    who: Who,
    Place(LutPlace { id }): Place<LutPlace>,
) -> Answer {
    let command = Command::DeleteLut(DeleteLutArgs { lut: id });
    Answer(run(&app, &who, command).await)
}

async fn false_color(
    Shared(app): Shared<App>,
    who: Who,
    Place(ViewPlace { view }): Place<ViewPlace>,
    Body(body): Body<FalseColorBody>,
) -> Answer {
    let FalseColorBody {
        area,
        field,
        false_color,
    } = body;
    let command = Command::FalseColor(FalseColorArgs {
        view,
        area,
        field,
        false_color,
    });
    Answer(run(&app, &who, command).await)
}

async fn field(
    Shared(app): Shared<App>,
    who: Who,
    Place(ViewPlace { view }): Place<ViewPlace>,
    Body(body): Body<FieldBody>,
) -> Answer {
    let FieldBody {
        area,
        field,
        source,
    } = body;
    let command = Command::Field(FieldArgs {
        view,
        area,
        field,
        source,
    });
    Answer(run(&app, &who, command).await)
}

async fn divide(
    Shared(app): Shared<App>,
    who: Who,
    Place(ViewPlace { view }): Place<ViewPlace>,
    Body(DivideBody { area, cols, rows }): Body<DivideBody>,
) -> Answer {
    let command = Command::Divide(DivideArgs {
        view,
        area,
        cols,
        rows,
    });
    Answer(run(&app, &who, command).await)
}

async fn settings(Shared(app): Shared<App>) -> Read<Settings> {
    Read(app.link.settings().await)
}

async fn set_settings(Shared(app): Shared<App>, who: Who, Body(s): Body<Settings>) -> Answer {
    Answer(run(&app, &who, Command::Settings(Box::new(s))).await)
}
