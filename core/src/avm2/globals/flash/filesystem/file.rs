//! `flash.filesystem.File` native methods

use crate::avm2::bytearray::ByteArrayStorage;
use crate::avm2::function::FunctionArgs;
use crate::avm2::object::ByteArrayObject;
use crate::avm2::parameters::ParametersExt;
use crate::avm2::{Activation, Error, Value};

/// The name the storage backend keeps a file of the application storage
/// directory under.
fn storage_name(path: &str) -> String {
    format!("app-storage/{path}")
}

/// The size of a file of the application storage directory, and -1 when
/// there is no such file.
pub fn size_in_storage<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let path = args.get_string(activation, 0).to_utf8_lossy().into_owned();

    Ok(
        match activation.context.storage.get_size(&storage_name(&path)) {
            Some(size) => (size as f64).into(),
            None => (-1.0).into(),
        },
    )
}

/// What a file of the application storage directory holds, and null when
/// there is no such file.
pub fn read_storage<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let path = args.get_string(activation, 0).to_utf8_lossy().into_owned();

    Ok(match activation.context.storage.get(&storage_name(&path)) {
        Some(bytes) => {
            let storage = ByteArrayStorage::from_vec(activation.context, bytes);
            ByteArrayObject::from_storage(activation.context, storage).into()
        }
        None => Value::Null,
    })
}

pub fn write_storage<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let path = args.get_string(activation, 0).to_utf8_lossy().into_owned();
    let data = args.get_object(activation, 1, "data")?;
    let data = data.as_bytearray().expect("Parameter must be a bytearray!");

    Ok(activation
        .context
        .storage
        .put(&storage_name(&path), data.bytes())
        .into())
}

pub fn remove_from_storage<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let path = args.get_string(activation, 0).to_utf8_lossy().into_owned();

    activation.context.storage.remove_key(&storage_name(&path));

    Ok(Value::Undefined)
}
