//! ITiledMap from @workadventure/tiled-map-type-guard 2.1.2 (package-lock.json).
//! Unknown fields are stripped by Zod except on strict external tileset references.
//! This checks structure only. MapValidator handles infinite maps and semantic checks.

use serde_json::Value;

#[derive(Clone, Copy)]
enum Rule {
    Str,
    Num,
    Bool,
    Version,
    Literal(&'static str),
    Choice(&'static [&'static str]),
    Array(&'static Rule),
    Numbers,
    Data,
    Object { required: Fields, optional: Fields },
    Layer,
    ObjectLayer,
    Property,
    Tileset,
}
use Rule::*;

// Fields of the same type are grouped when they have the same error boundary.
type Fields = &'static [(&'static str, Rule)];

const ROOT: Fields = &[
    ("layers", Array(&Layer)),
    ("tiledversion", Str),
    ("tilesets", Array(&Tileset)),
    ("type", Literal("map")),
    ("backgroundcolor", Str),
    ("compressionlevel height hexsidelength", Num),
    ("infinite", Bool),
    ("nextlayerid nextobjectid", Num),
    ("orientation", Choice(&["orthogonal", "isometric", "staggered", "hexagonal"])),
    ("parallaxoriginx parallaxoriginy", Num),
    ("properties", Array(&Property)),
    ("renderorder", Choice(&["right-down", "right-up", "left-down", "left-up"])),
    ("staggeraxis", Choice(&["x", "y"])),
    ("staggerindex", Choice(&["odd", "even"])),
    ("tileheight tilewidth", Num),
    ("class", Str),
    ("version", Version),
    ("width", Num),
];

const POINT: Rule = Object { required: &[("x y", Num)], optional: &[] };
const CHUNK: Rule = Object { required: &[("data", Data), ("height width x y", Num)], optional: &[] };
const TEXT: Rule = Object {
    required: &[("text", Str)],
    optional: &[
        ("bold italic kerning strikeout underline wrap", Bool),
        ("color fontfamily", Str),
        ("halign", Choice(&["center", "right", "justify", "left"])),
        ("pixelsize", Num),
        ("valign", Choice(&["center", "bottom", "top"])),
    ],
};
const MAP_OBJECT: Rule = Object {
    required: &[("id x y", Num), ("name", Str), ("visible", Bool)],
    optional: &[
        ("ellipse point", Bool),
        ("gid height rotation width", Num),
        ("polygon polyline", Array(&POINT)),
        ("properties", Array(&Property)),
        ("template type class", Str),
        ("text", TEXT),
    ],
};
const LAYER_FIELDS: Fields = &[
    ("height id offsetx offsety parallaxx parallaxy startx starty width x y", Num),
    ("properties", Array(&Property)),
    ("tintcolor class", Str),
];
const OBJECT_LAYER: Rule = Object {
    required: &[
        ("name", Str),
        ("objects", Array(&MAP_OBJECT)),
        ("opacity", Num),
        ("type", Literal("objectgroup")),
        ("visible", Bool),
    ],
    optional: &[("draworder", Str)],
};
const TERRAIN: Rule =
    Object { required: &[("name", Str), ("tile", Num)], optional: &[("properties", Array(&Property))] };
const TILE: Rule = Object {
    required: &[("id", Num)],
    optional: &[
        ("animation", Array(&Object { required: &[("duration tileid", Num)], optional: &[] })),
        ("x y width height probability", Num),
        ("objectgroup", ObjectLayer),
        ("properties", Array(&Property)),
        ("class type", Str),
        ("terrain", Array(&TERRAIN)),
    ],
};
const WANG_COLOR: Rule = Object {
    required: &[("name color", Str), ("tile probability", Num)],
    optional: &[("properties", Array(&Property)), ("type class", Str)],
};
const WANG_SET: Rule = Object {
    required: &[("name", Str), ("tile", Num), ("type", Choice(&["corner", "edge", "mixed"]))],
    optional: &[
        ("colors", Array(&WANG_COLOR)),
        ("properties", Array(&Property)),
        ("wangtiles", Array(&Object { required: &[("tileid", Num), ("wangid", Numbers)], optional: &[] })),
        ("class", Str),
    ],
};
const EMBEDDED: Rule = Object {
    required: &[("name", Str)],
    optional: &[
        ("backgroundcolor objectalignment tiledversion transparentcolor class", Str),
        ("columns firstgid id imageheight imagewidth margin spacing tilecount tileheight tilewidth", Num),
        ("fillmode", Choice(&["stretch", "preserve-aspect-fit"])),
        (
            "grid",
            Object {
                required: &[("width height", Num), ("orientation", Choice(&["orthogonal", "isometric"]))],
                optional: &[],
            },
        ),
        ("properties", Array(&Property)),
        ("terrains", Array(&TERRAIN)),
        ("tileoffset", POINT),
        ("tilerendersize", Choice(&["tile", "grid"])),
        ("tiles", Array(&TILE)),
        ("transformations", Object { required: &[], optional: &[("hflip vflip rotate preferuntransformed", Bool)] }),
        ("type", Literal("tileset")),
        ("version", Version),
        ("wangsets", Array(&WANG_SET)),
    ],
};

fn fields(value: &Value, schema: Fields, required: bool, path: &str, issues: &mut Vec<String>) -> bool {
    schema.iter().all(|(names, rule)| {
        names
            .split_ascii_whitespace()
            .all(|name| value.get(name).map_or(!required, |v| rule.matches(v, &format!("{path}.{name}"), issues)))
    })
}

impl Rule {
    fn matches(self, v: &Value, path: &str, issues: &mut Vec<String>) -> bool {
        match self {
            Str => v.is_string(),
            Num => v.is_number(),
            Bool => v.is_boolean(),
            Version => v.is_string() || v.is_number(),
            Literal(text) => v == text,
            Choice(options) => v.as_str().is_some_and(|s| options.contains(&s)),
            Numbers => v.as_array().is_some_and(|a| a.iter().all(Value::is_number)),
            Data => v.is_string() || Numbers.matches(v, path, issues),
            Array(item) => v
                .as_array()
                .is_some_and(|a| a.iter().enumerate().all(|(i, x)| item.matches(x, &format!("{path}.{i}"), issues))),
            Object { required, optional } => {
                v.is_object() && fields(v, required, true, path, issues) && fields(v, optional, false, path, issues)
            }
            Layer => layer(v, path, issues),
            ObjectLayer => OBJECT_LAYER.matches(v, path, issues) && fields(v, LAYER_FIELDS, false, path, issues),
            Tileset => tileset(v, path, issues),
            Property => property(v, path, issues),
        }
    }
}

fn layer(v: &Value, path: &str, issues: &mut Vec<String>) -> bool {
    if !v["name"].is_string() || !v["opacity"].is_number() || !v["visible"].is_boolean() {
        return false;
    }
    let valid = match v["type"].as_str() {
        Some("objectgroup") => OBJECT_LAYER.matches(v, path, issues),
        Some("group") => {
            Array(&Layer).matches(&v["layers"], &format!("{path}.layers"), issues)
                && fields(v, &[("draworder", Str)], false, path, issues)
        }
        Some("imagelayer") => v["image"].is_string() && fields(v, &[("repeatx repeaty", Bool)], false, path, issues),
        Some("tilelayer") => {
            fields(v, &[("data", Data), ("height id width", Num)], true, path, issues)
                && fields(
                    v,
                    &[("chunks", Array(&CHUNK)), ("compression", Str), ("encoding", Choice(&["csv", "base64"]))],
                    false,
                    path,
                    issues,
                )
        }
        _ => false,
    };
    valid && fields(v, LAYER_FIELDS, false, path, issues)
}

fn property(v: &Value, path: &str, issues: &mut Vec<String>) -> bool {
    if !v["name"].is_string() || v.get("propertytype").is_some_and(|t| !t.is_string()) {
        return false;
    }
    let value = v.get("value");
    match v["type"].as_str() {
        Some("string" | "color" | "file") => value.is_none_or(Value::is_string),
        Some("float") => value.is_none_or(Value::is_number),
        Some("bool") => value.is_none_or(Value::is_boolean),
        Some("class") => true,
        Some("int" | "object") => {
            if let Some(number) = value.and_then(Value::as_f64)
                && number.fract() != 0.0
            {
                issues.push(format!(r#"For field "{path}.value": Expected integer, received float"#));
            }
            value.is_none_or(Value::is_number)
        }
        _ => false,
    }
}

fn tileset(v: &Value, path: &str, issues: &mut Vec<String>) -> bool {
    let before = issues.len();
    if EMBEDDED.matches(v, path, issues)
        && (v["image"].is_string()
            || v["tiles"].as_array().into_iter().flatten().all(|tile| {
                tile["image"].is_string() && fields(tile, &[("imageheight imagewidth", Num)], false, path, issues)
            }))
    {
        return true;
    }
    issues.truncate(before);
    let Some(object) = v.as_object().filter(|_| v["firstgid"].is_number() && v["source"].is_string()) else {
        return false;
    };
    if object.len() > 2 {
        let extra = object
            .keys()
            .filter(|k| !matches!(k.as_str(), "source" | "firstgid"))
            .map(|k| format!("'{k}'"))
            .collect::<Vec<_>>();
        issues.push(format!(r#"For field "{path}": Unrecognized key(s) in object: {}"#, extra.join(", ")));
    }
    true
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn root_message(rule: Rule, value: Option<&Value>) -> String {
    if let Literal(text) = rule {
        return format!("Invalid literal value, expected \"{text}\"");
    }
    let Some(value) = value else { return "Required".into() };
    let expected = match rule {
        Str => "string",
        Num => "number",
        Bool => "boolean",
        Array(_) => "array",
        Choice(options) => {
            let choices = format!("'{}'", options.join("' | '"));
            return match value.as_str() {
                Some(actual) => format!("Invalid enum value. Expected {choices}, received '{actual}'"),
                None => format!("Expected {choices}, received {}", type_name(value)),
            };
        }
        _ => return "Invalid input".into(),
    };
    format!("Expected {expected}, received {}", type_name(value))
}

/// Zod's flatten groups issues by first path component. MapValidator joins those arrays as strings.
pub(super) fn errors(map: &Value) -> Option<String> {
    if !map.is_object() {
        return Some(String::new());
    }
    let mut groups = Vec::new();
    for &(names, rule) in ROOT {
        for name in names.split_ascii_whitespace() {
            let value = map.get(name);
            if value.is_none() && !matches!(name, "layers" | "tiledversion" | "tilesets" | "type") {
                continue;
            }
            let mut issues = Vec::new();
            if let (Array(item), Some(Value::Array(items))) = (rule, value) {
                for (i, child) in items.iter().enumerate() {
                    let path = format!("{name}.{i}");
                    let before = issues.len();
                    if !item.matches(child, &path, &mut issues) {
                        issues.truncate(before);
                        issues.push(format!(r#"For field "{path}": Invalid input"#));
                    }
                }
            } else if !value.is_some_and(|v| rule.matches(v, name, &mut issues)) {
                issues.push(format!(r#"For field "{name}": {}"#, root_message(rule, value)));
            }
            if !issues.is_empty() {
                groups.push(issues.join(","));
            }
        }
    }
    (!groups.is_empty()).then(|| groups.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::errors;
    use serde_json::{Value, json};

    fn map() -> Value {
        json!({"type":"map","layers":[],"tilesets":[],"tiledversion":"1.11.0"})
    }

    #[test]
    fn root_fields_follow_the_schema_order_and_unknown_fields_are_allowed() {
        assert_eq!(errors(&Value::Null).as_deref(), Some(""));
        let mut m = map();
        m["extension"] = json!(true);
        m["version"] = json!(1.2);
        assert_eq!(errors(&m), None);
        m.as_object_mut().unwrap().remove("tiledversion");
        m["tilesets"] = json!({});
        m["type"] = json!("tileset");
        m["orientation"] = json!("flat");
        m["width"] = json!(null);
        assert_eq!(
            errors(&m).unwrap(),
            concat!(
                "For field \"tiledversion\": Required\n",
                "For field \"tilesets\": Expected array, received object\n",
                "For field \"type\": Invalid literal value, expected \"map\"\n",
                "For field \"orientation\": Invalid enum value. Expected 'orthogonal' | 'isometric' | 'staggered' | 'hexagonal', received 'flat'\n",
                "For field \"width\": Expected number, received null"
            )
        );
    }

    #[test]
    fn nested_layer_union_errors_are_grouped_at_the_outer_layer() {
        let mut m = map();
        m["layers"] = json!([
            {"name":"g","type":"group","opacity":1,"visible":true,"layers":[
                {"name":"objects","type":"objectgroup","opacity":1,"visible":true,"objects":[
                    {"id":2,"name":"label","x":4,"y":5,"visible":false,"polygon":[{"x":0,"y":0}],
                     "text":{"text":"Start","halign":"center"}}
                ]},
                {"name":"image","type":"imagelayer","image":"bg.png","opacity":1,"visible":true}
            ]},
            {"name":"tiles","id":1,"type":"tilelayer","data":[1,2],"opacity":1,"visible":true,
             "width":2,"height":1,"chunks":[{"x":0,"y":0,"width":2,"height":1,"data":"AABB"}]}
        ]);
        assert_eq!(errors(&m), None);
        m["layers"][0]["layers"][0]["objects"][0]["text"]["halign"] = json!("middle");
        m["layers"][1]["chunks"][0]["data"] = json!([null]);
        assert_eq!(errors(&m).unwrap(), r#"For field "layers.0": Invalid input,For field "layers.1": Invalid input"#);
    }

    #[test]
    fn properties_check_typed_values_and_keep_integer_error_paths() {
        let mut m = map();
        m["properties"] = json!([
            {"name":"config","type":"class","value":{"nested":[false,null]}},
            {"name":"ref","type":"object","value":1.0},
            {"name":"enabled","type":"bool"}
        ]);
        assert_eq!(errors(&m), None);
        m["properties"][1]["value"] = json!(1.5);
        m["properties"][2]["value"] = json!("true");
        assert_eq!(
            errors(&m).unwrap(),
            r#"For field "properties.1.value": Expected integer, received float,For field "properties.2": Invalid input"#
        );
    }

    #[test]
    fn tileset_references_are_strict_and_embedded_tilesets_validate_tiles_and_wang_sets() {
        let mut m = map();
        m["tilesets"] = json!([
            {"source":"tiles.tsj","firstgid":1},
            {"name":"collection","tiles":[{"id":1,"image":"t.png","animation":[{"duration":80,"tileid":1}]}]},
            {"name":"sheet","image":"sheet.png","tiles":[{"id":1}],
             "wangsets":[{"name":"W","tile":2,"type":"edge","wangtiles":[{"tileid":2,"wangid":[1,0]}]}]}
        ]);
        assert_eq!(errors(&m), None);
        m["tilesets"][0]["extra"] = json!(true);
        m["tilesets"][1]["tiles"][0]["image"] = json!(null);
        m["tilesets"][2]["wangsets"][0]["wangtiles"][0]["wangid"] = json!(["bad"]);
        assert_eq!(
            errors(&m).unwrap(),
            r#"For field "tilesets.0": Unrecognized key(s) in object: 'extra',For field "tilesets.1": Invalid input,For field "tilesets.2": Invalid input"#
        );
    }
}
