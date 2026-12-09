//! Convert `bibread::read` JSON (pandoc.utils.references shape) into `citeproc::Reference<PandocInlines>`.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::citeproc::{
    Date, ItemId, Name, PandocInlines, Reference, Val, Variable, VariableType, variable_type,
};
use crate::markdown::ast::{Attr, Inline};

use super::Refused;

fn refuse<T>(why: &str) -> Result<T, Refused> {
    Err(Refused::new(why))
}

fn quoted_to_csl(ils: Vec<Inline>) -> Vec<Inline> {
    ils.into_iter()
        .map(|il| match il {
            Inline::Quoted(_, kids) => Inline::Span(
                Attr {
                    id: String::new(),
                    classes: vec!["csl-quoted".into()],
                    kv: Vec::new(),
                },
                quoted_to_csl(kids),
            ),
            Inline::Emph(x) => Inline::Emph(quoted_to_csl(x)),
            Inline::Strong(x) => Inline::Strong(quoted_to_csl(x)),
            Inline::Underline(x) => Inline::Underline(quoted_to_csl(x)),
            Inline::Strikeout(x) => Inline::Strikeout(quoted_to_csl(x)),
            Inline::Superscript(x) => Inline::Superscript(quoted_to_csl(x)),
            Inline::Subscript(x) => Inline::Subscript(quoted_to_csl(x)),
            Inline::SmallCaps(x) => Inline::SmallCaps(quoted_to_csl(x)),
            Inline::Span(a, x) => Inline::Span(a, quoted_to_csl(x)),
            other => other,
        })
        .collect()
}

pub fn from_bibread_json(v: &Value) -> Result<Reference<PandocInlines>, Refused> {
    let Some(obj) = v.as_object() else {
        return refuse("refs: reference is not a JSON object");
    };
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| Refused::new("refs: missing id"))?
        .to_string();
    let ref_type = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| Refused::new("refs: missing type"))?
        .to_string();

    let mut variables: BTreeMap<Variable, Val<PandocInlines>> = BTreeMap::new();

    for (k, val) in obj {
        if k == "id" || k == "type" {
            continue;
        }
        let var = Variable::new(k);
        match variable_type(&var) {
            VariableType::Date => {
                let d = Date::from_json_value(val)
                    .map_err(|e| Refused(format!("refs: bad date for {k}: {e}")))?;
                variables.insert(var, Val::Date(d));
            }
            VariableType::Name => {
                let Some(arr) = val.as_array() else {
                    return Err(Refused(format!("refs: name field {k} is not array")));
                };
                let mut names = Vec::with_capacity(arr.len());
                for item in arr {
                    names.push(parse_bibread_name(item)?);
                }
                variables.insert(var, Val::Names(names));
            }
            VariableType::String => {
                let s = val_to_plain_string(val)
                    .ok_or_else(|| Refused(format!("refs: expected string for {k}")))?;
                variables.insert(var, Val::Text(s));
            }
            VariableType::Standard | VariableType::Number | VariableType::Unknown => {
                if k == "note" {
                    let inls = json_to_inlines(val)?;
                    let plain = crate::citeproc::pandoc::stringify_inlines(&inls);
                    if plain.trim_start().starts_with("{:") {
                        return refuse("refs: cheater syntax in note field");
                    }
                    variables.insert(var, Val::Fancy(PandocInlines(quoted_to_csl(inls))));
                } else {
                    match val {
                        Value::Array(_) => {
                            let inls = quoted_to_csl(json_to_inlines(val)?);
                            variables.insert(var, Val::Fancy(PandocInlines(inls)));
                        }
                        Value::String(s) => {
                            variables.insert(var, Val::Text(s.clone()));
                        }
                        Value::Number(n) => {
                            if let Some(i) = n.as_i64() {
                                variables.insert(var, Val::Num(i as i32));
                            } else {
                                return Err(Refused(format!("refs: non-integer number for {k}")));
                            }
                        }
                        _ => {
                            return Err(Refused(format!("refs: unexpected value for {k}")));
                        }
                    }
                }
            }
        }
    }

    Ok(Reference {
        id: ItemId(id),
        ref_type,
        disambiguation: None,
        variables,
    })
}

/// Parse a `Name` object produced by `bibread::names`.
/// Unlike CSL-JSON, `bibread` has already separated particles into `dropping-particle`.
fn parse_bibread_name(v: &Value) -> Result<Name, Refused> {
    let Some(obj) = v.as_object() else {
        return refuse("refs: name is not object");
    };
    let get = |k: &str| -> Result<Option<String>, Refused> {
        match obj.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            _ => Err(Refused(format!("refs: non-string name part {k}"))),
        }
    };
    Ok(Name {
        family: get("family")?,
        given: get("given")?,
        dropping_particle: get("dropping-particle")?,
        non_dropping_particle: get("non-dropping-particle")?,
        suffix: get("suffix")?,
        comma_suffix: obj
            .get("comma-suffix")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        static_ordering: obj
            .get("static-ordering")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        literal: get("literal")?,
    })
}

fn val_to_plain_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(_) => {
            let inls = json_to_inlines(v).ok()?;
            Some(crate::citeproc::pandoc::stringify_inlines(&inls))
        }
        _ => None,
    }
}

pub fn json_to_inlines(v: &Value) -> Result<Vec<Inline>, Refused> {
    let Some(arr) = v.as_array() else {
        return refuse("refs: expected inline array");
    };
    arr.iter().map(json_to_inline).collect()
}

fn json_to_inline(v: &Value) -> Result<Inline, Refused> {
    let Some(obj) = v.as_object() else {
        return refuse("refs: inline is not object");
    };
    let tag = obj
        .get("t")
        .and_then(Value::as_str)
        .ok_or_else(|| Refused::new("refs: inline missing tag"))?;
    match tag {
        "Str" => {
            let s = obj
                .get("c")
                .and_then(Value::as_str)
                .ok_or_else(|| Refused::new("refs: Str missing text"))?;
            Ok(Inline::Str(s.to_string()))
        }
        "Space" => Ok(Inline::Space),
        "SoftBreak" => Ok(Inline::SoftBreak),
        "LineBreak" => Ok(Inline::LineBreak),
        "Emph" => Ok(Inline::Emph(json_to_inlines(
            obj.get("c").ok_or_else(|| Refused::new("refs: Emph missing c"))?,
        )?)),
        "Strong" => Ok(Inline::Strong(json_to_inlines(
            obj.get("c").ok_or_else(|| Refused::new("refs: Strong missing c"))?,
        )?)),
        "Underline" => Ok(Inline::Underline(json_to_inlines(
            obj.get("c").ok_or_else(|| Refused::new("refs: Underline missing c"))?,
        )?)),
        "Strikeout" => Ok(Inline::Strikeout(json_to_inlines(
            obj.get("c").ok_or_else(|| Refused::new("refs: Strikeout missing c"))?,
        )?)),
        "Superscript" => Ok(Inline::Superscript(json_to_inlines(
            obj.get("c").ok_or_else(|| Refused::new("refs: Superscript missing c"))?,
        )?)),
        "Subscript" => Ok(Inline::Subscript(json_to_inlines(
            obj.get("c").ok_or_else(|| Refused::new("refs: Subscript missing c"))?,
        )?)),
        "SmallCaps" => Ok(Inline::SmallCaps(json_to_inlines(
            obj.get("c").ok_or_else(|| Refused::new("refs: SmallCaps missing c"))?,
        )?)),
        "Quoted" => {
            let c = obj
                .get("c")
                .and_then(Value::as_array)
                .ok_or_else(|| Refused::new("refs: Quoted bad c"))?;
            if c.len() != 2 {
                return refuse("refs: Quoted bad c len");
            }
            let qt = c[0].get("t").and_then(Value::as_str).unwrap_or("");
            let is_double = match qt {
                "DoubleQuote" => true,
                "SingleQuote" => false,
                _ => return refuse("refs: Quoted unknown quote type"),
            };
            Ok(Inline::Quoted(is_double, json_to_inlines(&c[1])?))
        }
        "Span" => {
            let c = obj
                .get("c")
                .and_then(Value::as_array)
                .ok_or_else(|| Refused::new("refs: Span bad c"))?;
            if c.len() != 2 {
                return refuse("refs: Span bad c len");
            }
            let attr = json_to_attr(&c[0])?;
            Ok(Inline::Span(attr, json_to_inlines(&c[1])?))
        }
        other => Err(Refused(format!("refs: unsupported inline tag {other}"))),
    }
}

fn json_to_attr(v: &Value) -> Result<Attr, Refused> {
    let arr = v
        .as_array()
        .ok_or_else(|| Refused::new("refs: attr is not array"))?;
    if arr.len() != 3 {
        return refuse("refs: attr len != 3");
    }
    let id = arr[0]
        .as_str()
        .ok_or_else(|| Refused::new("refs: attr id not string"))?
        .to_string();
    let classes = arr[1]
        .as_array()
        .ok_or_else(|| Refused::new("refs: attr classes not array"))?
        .iter()
        .map(|x| {
            x.as_str()
                .map(str::to_string)
                .ok_or_else(|| Refused::new("refs: attr class not string"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let kv = arr[2]
        .as_array()
        .ok_or_else(|| Refused::new("refs: attr kv not array"))?
        .iter()
        .map(|pair| {
            let p = pair
                .as_array()
                .ok_or_else(|| Refused::new("refs: attr kv pair not array"))?;
            if p.len() != 2 {
                return refuse("refs: attr kv pair len != 2");
            }
            let k = p[0]
                .as_str()
                .ok_or_else(|| Refused::new("refs: attr k not string"))?
                .to_string();
            let val = p[1]
                .as_str()
                .ok_or_else(|| Refused::new("refs: attr v not string"))?
                .to_string();
            Ok((k, val))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Attr { id, classes, kv })
}
