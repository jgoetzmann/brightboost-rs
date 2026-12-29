//! JSON text, in the key order TypeScript builds its objects.
use crate::{board::Axial, molecule::Bond};
use alloc::string::String;
use brightboost_shared::js::number::write_int;

/// Appends `"key":n` after whatever punctuation `key` carries.
pub(crate) fn field(out: &mut String, key: &str, n: impl Into<i64>) {
    out.push_str(key);
    write_int(out, n.into());
}

/// Appends a cell. `r_first` is for one that is still the object the caller wrote, `r` before `q`.
pub(crate) fn axial(out: &mut String, cell: Axial, r_first: bool) {
    if r_first {
        field(out, "{\"r\":", cell.r);
        field(out, ",\"q\":", cell.q);
    } else {
        field(out, "{\"q\":", cell.q);
        field(out, ",\"r\":", cell.r);
    }
    out.push('}');
}

/// Appends `[a,b,…]`.
pub(crate) fn list<T>(
    out: &mut String,
    items: impl IntoIterator<Item = T>,
    mut each: impl FnMut(&mut String, T),
) {
    out.push('[');
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        each(out, item);
    }
    out.push(']');
}

pub(crate) fn bonds(out: &mut String, bonds: &[Bond]) {
    list(out, bonds, |out, bond| {
        field(out, "{\"a\":", bond.a);
        field(out, ",\"b\":", bond.b);
        field(out, ",\"order\":", bond.order);
        out.push('}');
    });
}
