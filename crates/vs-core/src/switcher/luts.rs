//! The own LUTs, which the fields of the views can have as their false colour.

use std::sync::Arc;

use vs_api::*;

use super::Switcher;
use super::sources::check_name;
use crate::layouts;
use crate::scenes::is_id;
use crate::{Applied, CommandError, LutTable, LutTables};

impl Switcher {
    /// The colours of the own LUTs. As long as nobody changes one of them it is always the same.
    pub fn lut_tables(&self) -> &Arc<LutTables> {
        &self.lut_tables
    }

    /// Adds an own LUT, or puts it in the place of the one with its id: the fields that have that one stay with it.
    /// `new`: only when there is none with this id.
    pub fn set_lut(
        &mut self,
        lut: Lut,
        table: LutTable,
        new: bool,
    ) -> Result<Applied, CommandError> {
        if new && self.lut_tables.contains_key(&lut.id) {
            return Err(CommandError::Exists(lut.id));
        }
        self.put_lut(lut, table)?;
        let effects = vec![self.repaired()];
        Ok(self.applied(None, effects))
    }

    pub(super) fn put_lut(&mut self, lut: Lut, table: LutTable) -> Result<(), CommandError> {
        if !is_id(&lut.id) || lut.id.len() > LONGEST_ID {
            let text = format!("'{}' is no id for a LUT", lut.id);
            return Err(CommandError::BadValue(text));
        }
        check_name(&lut.id, &lut.name)?;
        let old = self.luts.iter_mut().find(|old| old.id == lut.id);
        if old.is_none() && self.lut_tables.len() >= MAX_LUTS {
            let text = format!("there are already {MAX_LUTS} LUTs");
            return Err(CommandError::Full(text));
        }
        Arc::make_mut(&mut self.lut_tables).insert(lut.id.clone(), table);
        match old {
            Some(old) => *old = lut,
            None => self.luts.push(lut),
        }
        Ok(())
    }

    /// The fields that have it show their pictures as they are.
    pub(super) fn delete_lut(&mut self, id: &str) -> Result<(), CommandError> {
        if !self.lut_tables.contains_key(id) {
            return Err(CommandError::NotFound("LUT"));
        }
        Arc::make_mut(&mut self.lut_tables).remove(id);
        self.luts.retain(|lut| lut.id != id);
        for layout in self.views.values_mut() {
            without_lost(&self.luts, fields(layout));
        }
        without_lost(&self.luts, self.aside.iter_mut().map(|one| &mut one.field));
        Ok(())
    }
}

pub(crate) fn fields(layout: &mut Layout) -> impl Iterator<Item = &mut Field> {
    layout.areas.iter_mut().flat_map(|area| &mut area.fields)
}

/// Takes the LUTs that are not there from the fields. Whether there was one.
pub(crate) fn without_lost<'a>(luts: &[Lut], fields: impl Iterator<Item = &'a mut Field>) -> bool {
    let is_lost = |field: &&mut Field| layouts::is_lost(&field.false_color, luts);
    let mut was_there = false;
    for field in fields.filter(is_lost) {
        field.false_color = FalseColor::Off;
        was_there = true;
    }
    was_there
}
