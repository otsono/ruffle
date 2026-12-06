//! `flash.desktop.NativeApplication` native methods

use crate::avm2::function::FunctionArgs;
use crate::avm2::parameters::ParametersExt;
use crate::avm2::{Activation, Error, Value};

/// Implements `NativeApplication.exit`
pub fn exit<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let exit_code = args.get_i32(0);
    // The application exits once the current code is done, as in AIR.
    activation.context.ui.exit_application(exit_code);
    Ok(Value::Undefined)
}
