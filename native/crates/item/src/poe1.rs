use crate::{ParsedItem, parse::tier};
pub fn normalize(item: &mut ParsedItem) {
    let name = &mut item.base_type;
    if let Some(base) = name
        .strip_prefix("Synthesised ")
        .or_else(|| name.strip_prefix("결합된 "))
    {
        *name = base.into();
    }
    if let Some((base, n)) = tier(name) {
        item.map_tier = Some(n);
        *name = base.into();
    }
}
pub fn is_viscera(class: Option<&str>, d: &crate::GameData) -> bool {
    class.is_some() && class == d.key("VISCERA_CLASS")
}
