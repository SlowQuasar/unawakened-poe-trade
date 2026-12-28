use crate::{ParsedItem, parse::tier};
pub fn normalize(item: &mut ParsedItem) {
    let name = &item.base_type;
    item.map_tier = tier(name).map(|(_, n)| n);
    if let Some((base, s)) = name.split_once(" (")
        && let Some(n) = s
            .strip_suffix(')')
            .and_then(|v| v.strip_prefix("Level ").or_else(|| v.strip_suffix("레벨")))
            .and_then(|v| v.parse().ok())
    {
        item.gem_level = Some(n);
        item.base_type = base.into();
    }
}
