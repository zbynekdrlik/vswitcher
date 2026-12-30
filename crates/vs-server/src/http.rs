use aide::axum::ApiRouter;
use aide::axum::routing::{get_with, post_with, put_with};
use aide::openapi::Info;
use aide::transform::TransformOperation;
use axum::extract::{DefaultBodyLimit, State as Shared};
use axum::http::StatusCode;
use axum::{Json, Router};
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::task::spawn_blocking;
use vs_api::*;
use vs_core::LutTable;
use vs_link::Questions;
use vs_look::{Cube, CubeError};
use wstack_state::{Body, Place, Who, to_the_end};

use crate::{App, ears, live, page, rig};

#[derive(Deserialize, JsonSchema)]
struct LayerPlace {
    /// The source in CG.
    layer: SourceId,
}

#[derive(Deserialize, JsonSchema)]
pub(crate) struct SourcePlace {
    pub(crate) id: SourceId,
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

const LIVE: &str = "For the page of vswitcher itself. The messages are those of `wstack-view` and change with it; a \
    program takes the multiview or a camera over NDI.";
const HEARD: &str = "Each binary message is 20 ms of it, a packet of Opus, stereo at 48 kHz. A text says in Slovak why \
    there is no sound, and an empty one only that the server is there. A page takes the player of `wstack-listen`.";

type Op<'a> = TransformOperation<'a>;

fn about(tag: &'static str, summary: &'static str) -> impl FnOnce(Op<'_>) -> Op<'_> {
    move |op| op.tag(tag).summary(summary)
}

pub(crate) fn routes(app: App) -> Router {
    let info = Info {
        title: "vswitcher".into(),
        version: app.about.version.clone(),
        summary: Some("Controls and reads vswitcher on the strih".into()),
        description: Some(
            "What runs here and how it is, is beside this API, at `/api/status`.".into(),
        ),
        ..Info::default()
    };
    let own = ApiRouter::new()
        .api_route(
            "/cameras",
            get_with(
                cameras,
                about("State", "How the pictures of the cameras come"),
            ),
        )
        .api_route(
            "/cameras/{id}/live",
            get_with(live::camera, |op| {
                about("State", "WebSocket: the live picture of a camera")(op).description(LIVE)
            }),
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
            "/listen/program",
            get_with(ears::program, |op| {
                about("State", "WebSocket: the sound of the program")(op).description(HEARD)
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
                about("State", "WebSocket: the live picture of the multiview")(op).description(LIVE)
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
        )
        .with_state(app.clone());
    let beside = rig::routes()
        .merge(page::routes(app.about.page))
        .method_not_allowed_fallback(wrong_method);
    app.door.clone().router(info, own, beside.with_state(app))
}

async fn wrong_method() -> (StatusCode, Json<Failed>) {
    let text = "this address is not asked in this way";
    let failed = Failed::new(ErrorCode::BadRequest, text);
    (StatusCode::METHOD_NOT_ALLOWED, Json(failed))
}

async fn cameras(Shared(app): Shared<App>) -> Result<Json<Vec<Reception>>, Failed> {
    app.link().cameras().await.map(Json)
}

async fn performance(Shared(app): Shared<App>) -> Result<Json<Performance>, Failed> {
    app.link().performance().await.map(Json)
}

async fn sound(Shared(app): Shared<App>) -> Result<Json<CountedSound>, Failed> {
    app.link().sound().await.map(Json)
}

async fn preview(Shared(app): Shared<App>, who: Who, Body(a): Body<PreviewArgs>) -> Outcome {
    app.door.run(&who, Command::Preview(a)).await
}

async fn take(Shared(app): Shared<App>, who: Who, Body(a): Body<TakeArgs>) -> Outcome {
    app.door.run(&who, Command::Take(a)).await
}

async fn program(Shared(app): Shared<App>, who: Who, Body(a): Body<ProgramArgs>) -> Outcome {
    app.door.run(&who, Command::Program(a)).await
}

async fn cg(
    Shared(app): Shared<App>,
    who: Who,
    Place(LayerPlace { layer }): Place<LayerPlace>,
    Body(CgBody { on, fade_ms }): Body<CgBody>,
) -> Outcome {
    let command = Command::Cg(CgArgs { layer, on, fade_ms });
    app.door.run(&who, command).await
}

async fn moderatori(Shared(app): Shared<App>, who: Who, Body(a): Body<ModeratoriArgs>) -> Outcome {
    app.door.run(&who, Command::Moderatori(a)).await
}

async fn grading(Shared(app): Shared<App>, who: Who, Body(a): Body<GradingArgs>) -> Outcome {
    app.door.run(&who, Command::Grading(a)).await
}

async fn crew(Shared(app): Shared<App>, who: Who, Body(a): Body<CrewArgs>) -> Outcome {
    app.door.run(&who, Command::Crew(a)).await
}

async fn measurement_code(
    Shared(app): Shared<App>,
    who: Who,
    Body(a): Body<MeasurementCodeArgs>,
) -> Outcome {
    app.door.run(&who, Command::MeasurementCode(a)).await
}

async fn recording(Shared(app): Shared<App>, who: Who, Body(a): Body<RecordingArgs>) -> Outcome {
    app.door.run(&who, Command::Recording(a)).await
}

async fn camera_recording(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
    Body(RecordingArgs { active }): Body<RecordingArgs>,
) -> Outcome {
    let command = Command::CameraRecording(CameraRecordingArgs { source: id, active });
    app.door.run(&who, command).await
}

async fn output(
    Shared(app): Shared<App>,
    who: Who,
    Place(OutputPlace { output }): Place<OutputPlace>,
    Body(Output { show }): Body<Output>,
) -> Outcome {
    let command = Command::Output(OutputArgs { output, show });
    app.door.run(&who, command).await
}

async fn set_scene(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
    Body(SceneBody { name, items, new }): Body<SceneBody>,
) -> Outcome {
    let scene = SceneArgs {
        scene: id,
        name,
        items,
        new,
    };
    app.door.run(&who, Command::Scene(scene)).await
}

async fn delete_scene(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
) -> Outcome {
    let command = Command::DeleteScene(DeleteSceneArgs { scene: id });
    app.door.run(&who, command).await
}

async fn switch_item(
    Shared(app): Shared<App>,
    who: Who,
    Place(ItemPlace { id, source }): Place<ItemPlace>,
    Body(ItemBody { on, step }): Body<ItemBody>,
) -> Outcome {
    let item = SceneItemArgs {
        scene: id,
        source,
        on,
        step,
    };
    app.door.run(&who, Command::SceneItem(item)).await
}

async fn add_item(
    Shared(app): Shared<App>,
    who: Who,
    Place(ItemPlace { id, source }): Place<ItemPlace>,
    Body(NewItemBody { on }): Body<NewItemBody>,
) -> Outcome {
    let item = AddSceneItemArgs {
        scene: id,
        source,
        on,
    };
    app.door.run(&who, Command::AddSceneItem(item)).await
}

async fn delete_item(
    Shared(app): Shared<App>,
    who: Who,
    Place(ItemPlace { id, source }): Place<ItemPlace>,
) -> Outcome {
    let item = DeleteSceneItemArgs { scene: id, source };
    app.door.run(&who, Command::DeleteSceneItem(item)).await
}

async fn set_source(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
    Body(change): Body<SourceChange>,
) -> Outcome {
    let command = Command::Source(SourceArgs { source: id, change });
    app.door.run(&who, command).await
}

async fn delete_source(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
) -> Outcome {
    let command = Command::DeleteSource(DeleteSourceArgs { source: id });
    app.door.run(&who, command).await
}

async fn ndi(
    Shared(app): Shared<App>,
    who: Who,
    Place(OutputPlace { output }): Place<OutputPlace>,
    Body(OnBody { on }): Body<OnBody>,
) -> Outcome {
    let command = Command::Ndi(NdiArgs { output, on });
    app.door.run(&who, command).await
}

async fn reload(
    Shared(app): Shared<App>,
    who: Who,
    Place(SourcePlace { id }): Place<SourcePlace>,
) -> Outcome {
    app.door
        .run(&who, Command::Reload(ReloadArgs { source: id }))
        .await
}

async fn view(
    Shared(app): Shared<App>,
    Place(ViewPlace { view }): Place<ViewPlace>,
) -> Result<Json<Layout>, Failed> {
    app.link().watch().await.and_then(|mut w| {
        let none = || Failed::new(ErrorCode::NotFound, "vswitcher has no such layout");
        w.state.views.remove(&view).map(Json).ok_or_else(none)
    })
}

async fn set_view(
    Shared(app): Shared<App>,
    who: Who,
    Place(ViewPlace { view }): Place<ViewPlace>,
    Body(layout): Body<Layout>,
) -> Outcome {
    let said = format!("layout of {view:?}");
    let asked = async move { app.link().set_view(view, layout).await };
    to_the_end(&who, &said, asked).await
}

/// The file is read here, so that whoever makes the pictures gets only the finished table. It can come over a slow
/// Wi-Fi.
async fn set_lut(
    Shared(app): Shared<App>,
    who: Who,
    Place(LutPlace { id }): Place<LutPlace>,
    Body(LutBody { name, text, new }): Body<LutBody, 30>,
) -> Outcome {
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
                return Failed::new(ErrorCode::BadRequest, e.to_string()).into();
            }
            // The work did not get to its end.
            Err(e) => return Failed::new(ErrorCode::Unavailable, e.to_string()).into(),
        };
        let points = points as u32;
        let lut = Lut { id, name, points };
        app.link().set_lut(lut, table, new).await
    };
    to_the_end(&who, &said, asked).await
}

async fn delete_lut(
    Shared(app): Shared<App>,
    who: Who,
    Place(LutPlace { id }): Place<LutPlace>,
) -> Outcome {
    let command = Command::DeleteLut(DeleteLutArgs { lut: id });
    app.door.run(&who, command).await
}

async fn false_color(
    Shared(app): Shared<App>,
    who: Who,
    Place(ViewPlace { view }): Place<ViewPlace>,
    Body(body): Body<FalseColorBody>,
) -> Outcome {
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
    app.door.run(&who, command).await
}

async fn field(
    Shared(app): Shared<App>,
    who: Who,
    Place(ViewPlace { view }): Place<ViewPlace>,
    Body(body): Body<FieldBody>,
) -> Outcome {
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
    app.door.run(&who, command).await
}

async fn divide(
    Shared(app): Shared<App>,
    who: Who,
    Place(ViewPlace { view }): Place<ViewPlace>,
    Body(DivideBody { area, cols, rows }): Body<DivideBody>,
) -> Outcome {
    let command = Command::Divide(DivideArgs {
        view,
        area,
        cols,
        rows,
    });
    app.door.run(&who, command).await
}

async fn settings(Shared(app): Shared<App>) -> Result<Json<Settings>, Failed> {
    app.link().settings().await.map(Json)
}

async fn set_settings(Shared(app): Shared<App>, who: Who, Body(s): Body<Settings>) -> Outcome {
    app.door.run(&who, Command::Settings(Box::new(s))).await
}
