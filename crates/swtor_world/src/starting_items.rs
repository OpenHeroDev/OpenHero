//! The items a new character of each combat style starts with. The style's
//! class record (`class.pc.advanced.<style>`) names a package, and the game's
//! table of item sets lists the package's items.

use fmt_swtor::gom::fields::{Field, Value};

use crate::catalog::PrototypeCatalog;

/// `chrAdvancedClassDataStarterItemPkg`: the style's package.
const STYLE_PACKAGE: u64 = 0x4000_004e_ab9e_c8c0;
/// `itmSetTablePackageMap`: every package of the table by its number.
const PACKAGES: u64 = 0x4000_0009_c78e_fffa;
/// `itmSetTablePackageItems`: a package's items.
const PACKAGE_ITEMS: u64 = 0x4000_0007_ee6d_c935;
/// `itmSetTableItemDescSpec` and `itmSetTableItemDescQuantity`.
const ITEM: u64 = 0x4000_0009_c78e_fff9;
const COUNT: u64 = 0x4000_0007_ee6d_c937;

/// The combat styles by their names in the game's data. The Vanguard is
/// `specialist`, and the Sage is `force_wizard`.
pub const STYLES: [&str; 16] = [
    "guardian",
    "sentinel",
    "force_wizard",
    "shadow",
    "commando",
    "specialist",
    "gunslinger",
    "scoundrel",
    "juggernaut",
    "marauder",
    "sorcerer",
    "assassin",
    "mercenary",
    "powertech",
    "sniper",
    "operative",
];

fn field(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

/// The items of `style`'s package and how many there are of each.
pub fn package(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    style: &str,
) -> Vec<(u64, i64)> {
    let read = || {
        let class = catalog
            .fields_by_name(install, &format!("class.pc.advanced.{style}"))
            .ok()?;
        let wanted = field(&class.fields, STYLE_PACKAGE)?;
        let table = catalog
            .fields_by_name(install, "itmSetTablePrototype")
            .ok()?;
        let Value::Map(packages) = field(&table.fields, PACKAGES)? else {
            return None;
        };
        let Value::Object(package) = &packages.iter().find(|(k, _)| k == wanted)?.1 else {
            return None;
        };
        let Value::List(items) = field(package, PACKAGE_ITEMS)? else {
            return None;
        };
        Some(
            items
                .iter()
                .filter_map(|item| {
                    let Value::Object(item) = item else {
                        return None;
                    };
                    let Some(Value::Ref(id)) = field(item, ITEM) else {
                        return None;
                    };
                    let count = match field(item, COUNT) {
                        Some(Value::Int(n)) => *n,
                        _ => 1,
                    };
                    Some((*id, count))
                })
                .collect(),
        )
    };
    read().unwrap_or_default()
}
