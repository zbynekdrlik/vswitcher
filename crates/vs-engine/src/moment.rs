//! All that the pictures besides the program are made of, and what a source looks like in them.

use std::sync::Arc;

use vs_api::{Level, Performance, SourceId, State};
use vs_core::{Look, LutTables};
use vs_gpu::{Error, Inputs, Kept, Plan};

use crate::program::{Came, Shown};

/// A slot whose program is finished.
#[derive(Clone)]
pub struct Moment {
    pub frame: u64,
    /// When the slot of the program starts, in nanoseconds since the Unix epoch.
    pub grid_ns: i64,
    pub state: Arc<State>,
    /// How loud the program is, when somebody has just said it.
    pub level: Option<Level>,
    pub performance: Arc<Performance>,
    /// The colours of the own LUTs that the state has.
    pub lut_tables: Arc<LutTables>,
    pub program: Plan,
    /// What is shown where there is nothing.
    pub black: Kept,
    pub shown: Shown,
    /// False while the processor makes the program. The other pictures need a card.
    pub has_card: bool,
}

impl Moment {
    /// What a source looks like, or one of the names that a field of a view can have. `None` when it has no
    /// picture.
    pub(crate) fn picture(&self, source: &SourceId) -> Option<Plan> {
        if self.is_program(source) {
            return Some(self.program.clone());
        }
        self.cut(&self.look(source)?)
    }

    /// The camera that is seen there, or what lies lowest where none is. Of a fade in the program the one that comes.
    pub(crate) fn seen(&self, source: &SourceId) -> Option<SourceId> {
        let look = self.look(source)?;
        let lowest = look.over.first().map(|over| over.source.clone());
        look.camera.or(lowest)
    }

    fn is_program(&self, source: &SourceId) -> bool {
        let shown = match source.as_str() {
            "grading" => &self.state.grading.source,
            _ => source,
        };
        shown.as_str() == SourceId::PROGRAM
    }

    fn look(&self, source: &SourceId) -> Option<Look> {
        let state = &self.state;
        match source.as_str() {
            _ if self.is_program(source) => Look::of(&state.program, state),
            "preview" => Look::of(&state.preview, state),
            // Shading sets the camera itself, whatever lies over it in its scene.
            "grading" => Some(Look::camera(state.grading.source.clone())),
            "cg" => Some(Look::cg(state)),
            _ => Look::of(source, state),
        }
    }

    /// A camera alone, whatever lies over it in its scene.
    pub(crate) fn camera(&self, id: &SourceId) -> Option<Plan> {
        self.cut(&Look::camera(id.clone()))
    }

    /// A camera as it comes, also when it is made larger everywhere else. `None` when nothing comes from it now, so
    /// that nobody takes a picture that stands for a live one.
    pub(crate) fn uncut(&self, camera: &SourceId) -> Option<Plan> {
        let came = (self.shown.cameras.iter()).find(|came| came.source == *camera)?;
        if !came.is_live() {
            return None;
        }
        let as_it_came = self.shown.uncut.get(camera).unwrap_or(&came.picture);
        let picture = as_it_came.as_ref()?;
        Some(Plan::cut(picture.clone()))
    }

    fn cut(&self, look: &Look) -> Option<Plan> {
        self.shown.side(look, &self.black).map(Plan::cut)
    }

    /// The same with the pictures of `inputs`. A camera that is off keeps its last picture, which can be from a
    /// card that was open before. Such a picture is taken over to this one. A layer cannot be taken over, but a
    /// new one comes soon.
    pub(crate) fn with_own(&self, inputs: &Inputs) -> Result<Self, Error> {
        let mut shown = self.shown.clone();
        for Came { picture, .. } in &mut shown.cameras {
            let own = picture.as_ref().map(|picture| inputs.own(picture));
            *picture = own.transpose()?;
        }
        for picture in shown.uncut.values_mut().flatten() {
            *picture = inputs.own(picture)?;
        }
        for Came { picture, .. } in &mut shown.layers {
            picture.take_if(|layer| !inputs.has_layer(layer));
        }
        Ok(Self {
            program: inputs.with_own(&self.program)?,
            black: inputs.own(&self.black)?,
            shown,
            ..self.clone()
        })
    }
}
