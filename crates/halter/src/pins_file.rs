//! Reads and writes the user's approvals in Halter's home folder.

use halter_core::pins::Pins;

use crate::exit::Outcome;
use crate::halter_home::pins_path;

/// What the user has approved. Fails when it can't be read.
pub(crate) fn read_pins() -> Result<Pins, Outcome> {
    let path = pins_path().map_err(Outcome::CannotRun)?;
    Pins::read(&path).map_err(|error| Outcome::CannotRun(error.to_string()))
}

/// Writes down what the user has approved, which should have been read just before, since they may
/// have approved something else meanwhile.
pub(crate) fn write_pins(pins: &Pins) -> Result<(), Outcome> {
    let path = pins_path().map_err(Outcome::CannotRun)?;
    pins.write(&path)
        .map_err(|error| Outcome::CannotRun(error.to_string()))
}
