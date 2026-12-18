//! Ergonomic values over an ordered, exact-number JSON parser.
//! Object keys are always data; numbers carry only their parsed source text.
pub use crate::pystring::PyString;
use std::{
    borrow::Cow,
    collections::BTreeSet,
    fmt,
    ops::{Index, IndexMut},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(Number),
    String(PyString),
    Array(Vec<Value>),
    Object(Object),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Number(String);
impl Number {
    pub fn as_f64(&self) -> Option<f64> {
        self.0.parse().ok()
    }
    /// Render the decoded value using Python's `str(json.loads(token))` rules so
    /// decoded-equal number tokens produce identical identity strings while JSON
    /// output still retains the original source token.
    pub fn to_python_string(&self) -> String {
        match self.0.as_str() {
            "NaN" => return "nan".into(),
            "Infinity" => return "inf".into(),
            "-Infinity" => return "-inf".into(),
            _ => {}
        }
        if !self.0.contains(['.', 'e', 'E']) {
            return if self.0 == "-0" {
                "0".into()
            } else {
                self.0.clone()
            };
        }
        let Ok(f) = self.0.parse::<f64>() else {
            return self.0.clone();
        };
        if f.is_nan() {
            return "nan".into();
        }
        if f == f64::INFINITY {
            return "inf".into();
        }
        if f == f64::NEG_INFINITY {
            return "-inf".into();
        }
        if f == 0.0 {
            return if f.is_sign_negative() {
                "-0.0".into()
            } else {
                "0.0".into()
            };
        }
        let sign = if f.is_sign_negative() { "-" } else { "" };
        let sci = format!("{:e}", f.abs());
        let (mantissa, exp_str) = sci.split_once('e').expect("scientific format");
        let exp: i32 = exp_str.parse().expect("scientific exponent");
        if !(-4..16).contains(&exp) {
            let exp_sign = if exp < 0 { '-' } else { '+' };
            return format!("{sign}{mantissa}e{exp_sign}{:02}", exp.unsigned_abs());
        }
        let digits: String = mantissa.chars().filter(|&c| c != '.').collect();
        if exp < 0 {
            let zeros = "0".repeat((-exp - 1) as usize);
            format!("{sign}0.{zeros}{digits}")
        } else {
            let int_len = (exp + 1) as usize;
            if int_len >= digits.len() {
                let zeros = "0".repeat(int_len - digits.len());
                format!("{sign}{digits}{zeros}.0")
            } else {
                format!("{sign}{}.{}", &digits[..int_len], &digits[int_len..])
            }
        }
    }
}
impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object(Vec<(PyString, Value)>);
impl Object {
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.0.iter().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    pub fn get_string(&self, k: &PyString) -> Option<&Value> {
        self.0.iter().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    pub fn get_mut(&mut self, k: &str) -> Option<&mut Value> {
        self.0.iter_mut().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    pub fn insert(&mut self, k: PyString, v: Value) {
        if let Some((_, old)) = self.0.iter_mut().find(|(key, _)| key == &k) {
            *old = v;
        } else {
            self.0.push((k, v));
        }
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&PyString, &Value) -> bool) {
        self.0.retain(|(k, v)| keep(k, v));
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&PyString, &Value)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
}
impl<'a> IntoIterator for &'a Object {
    type Item = (&'a PyString, &'a Value);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (PyString, Value)>,
        fn(&'a (PyString, Value)) -> Self::Item,
    >;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(k, v)| (k, v))
    }
}
impl Value {
    pub fn get(&self, k: &str) -> Option<&Self> {
        self.as_object()?.get(k)
    }
    pub fn as_str(&self) -> Option<&str> {
        if let Self::String(s) = self {
            s.as_str()
        } else {
            None
        }
    }
    pub fn as_array(&self) -> Option<&Vec<Self>> {
        if let Self::Array(a) = self {
            Some(a)
        } else {
            None
        }
    }
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Self>> {
        if let Self::Array(a) = self {
            Some(a)
        } else {
            None
        }
    }
    pub fn as_object(&self) -> Option<&Object> {
        if let Self::Object(o) = self {
            Some(o)
        } else {
            None
        }
    }
    pub fn as_object_mut(&mut self) -> Option<&mut Object> {
        if let Self::Object(o) = self {
            Some(o)
        } else {
            None
        }
    }
    pub fn as_u64(&self) -> Option<u64> {
        if let Self::Number(n) = self {
            n.0.parse().ok()
        } else {
            None
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        if let Self::Number(n) = self {
            n.0.parse().ok()
        } else {
            None
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
    pub fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }
    pub fn is_boolean(&self) -> bool {
        matches!(self, Self::Bool(_))
    }
    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }
    pub(crate) fn into_dispatch_receipt(self) -> Result<Self, String> {
        if !self.has_nonfinite_constant() {
            return Ok(self);
        }
        // Preserve the CLI's UTF-8 error when both faults are projected.
        if self.has_lone() {
            return Err("UnicodeEncodeError: utf-8 cannot encode isolated surrogate".into());
        }
        Err("non-finite number in observer dispatch receipt".into())
    }

    // Match source tokens: a valid JSON exponent can overflow f64.
    fn has_nonfinite_constant(&self) -> bool {
        match self {
            Self::Number(n) => matches!(n.0.as_str(), "NaN" | "Infinity" | "-Infinity"),
            Self::Array(items) => items.iter().any(Self::has_nonfinite_constant),
            Self::Object(fields) => fields.iter().any(|(_, v)| v.has_nonfinite_constant()),
            _ => false,
        }
    }
    pub fn has_lone(&self) -> bool {
        match self {
            Self::String(s) => s.has_lone(),
            Self::Array(a) => a.iter().any(Self::has_lone),
            Self::Object(o) => o.iter().any(|(k, v)| k.has_lone() || v.has_lone()),
            _ => false,
        }
    }
    pub fn as_pystr(&self) -> Option<&PyString> {
        if let Self::String(s) = self {
            Some(s)
        } else {
            None
        }
    }
    pub fn encode(&self) -> String {
        self.render(false, None, 0)
    }
    pub fn pretty(&self, ascii: bool) -> String {
        self.render(ascii, Some(1), 0)
    }
    fn render(&self, ascii: bool, indent: Option<usize>, depth: usize) -> String {
        let gap = if indent.is_some() { " " } else { "" };
        let (open, close, items) = match self {
            Self::Null => return "null".into(),
            Self::Bool(b) => return b.to_string(),
            Self::Number(n) => return n.to_string(),
            Self::String(s) => return s.quote(ascii),
            Self::Array(a) => (
                "[",
                "]",
                a.iter()
                    .map(|v| v.render(ascii, indent, depth + 1))
                    .collect::<Vec<_>>(),
            ),
            Self::Object(o) => (
                "{",
                "}",
                o.iter()
                    .map(|(k, v)| {
                        format!(
                            "{}:{gap}{}",
                            k.quote(ascii),
                            v.render(ascii, indent, depth + 1)
                        )
                    })
                    .collect(),
            ),
        };
        if items.is_empty() {
            return format!("{open}{close}");
        }
        if let Some(width) = indent {
            let pad = " ".repeat(width * (depth + 1));
            format!(
                "{open}\n{pad}{}\n{}{close}",
                items.join(&format!(",\n{pad}")),
                " ".repeat(width * depth)
            )
        } else {
            format!("{open}{}{close}", items.join(","))
        }
    }
}
pub fn from_str(s: &str) -> Result<Value, String> {
    let mut parser = Containers { text: s, pos: 0 };
    let value = parser.value(0)?;
    parser.ws();
    if parser.pos != s.len() {
        return Err("trailing bytes".into());
    }
    Ok(value)
}

struct Containers<'a> {
    text: &'a str,
    pos: usize,
}
impl Containers<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }
    fn ws(&mut self) {
        while self
            .peek()
            .is_some_and(|b| matches!(b, b' ' | b'\r' | b'\n' | b'\t'))
        {
            self.pos += 1;
        }
    }
    fn string(&mut self) -> Result<Value, String> {
        if self.peek() != Some(b'"') {
            return Err("object key must be a string".into());
        }
        let start = self.pos;
        self.pos += 1;
        while let Some(b) = self.peek() {
            self.pos += 1;
            if b == b'\\' {
                if self.peek().is_none() {
                    break;
                }
                self.pos += 1;
            } else if b == b'"' {
                return PyString::decode(&self.text[start..self.pos]).map(Value::String);
            }
        }
        Err("unterminated string".into())
    }
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        use std::collections::{HashMap, hash_map::Entry};
        self.ws();
        match self.peek() {
            Some(b'"') => self.string(),
            Some(open @ (b'{' | b'[')) => {
                if depth >= 127 {
                    return Err("nesting limit".into());
                }
                self.pos += 1;
                self.ws();
                let close = if open == b'{' { b'}' } else { b']' };
                // A duplicate key keeps its first position and takes the last value,
                // as Object::insert does, with each key's position indexed.
                let mut object = Vec::new();
                let mut position: HashMap<PyString, usize> = HashMap::new();
                let mut array = Vec::new();
                if self.peek() == Some(close) {
                    self.pos += 1;
                    return Ok(if open == b'{' {
                        Value::Object(Object(object))
                    } else {
                        Value::Array(array)
                    });
                }
                loop {
                    if open == b'{' {
                        self.ws();
                        let Value::String(key) = self.string()? else {
                            unreachable!()
                        };
                        self.ws();
                        if self.peek() != Some(b':') {
                            return Err("object colon".into());
                        }
                        self.pos += 1;
                        let value = self.value(depth + 1)?;
                        match position.entry(key) {
                            Entry::Occupied(slot) => object[*slot.get()].1 = value,
                            Entry::Vacant(slot) => {
                                object.push((slot.key().clone(), value));
                                slot.insert(object.len() - 1);
                            }
                        }
                    } else {
                        array.push(self.value(depth + 1)?);
                    }
                    self.ws();
                    match self.peek() {
                        Some(b',') => {
                            self.pos += 1;
                        }
                        Some(b) if b == close => {
                            self.pos += 1;
                            break;
                        }
                        _ => return Err("container separator".into()),
                    }
                }
                Ok(if open == b'{' {
                    Value::Object(Object(object))
                } else {
                    Value::Array(array)
                })
            }
            _ => {
                let start = self.pos;
                while self.peek().is_some_and(|b| {
                    !matches!(b, b' ' | b'\r' | b'\n' | b'\t' | b',' | b']' | b'}')
                }) {
                    self.pos += 1;
                }
                let token = &self.text[start..self.pos];
                if matches!(token, "NaN" | "Infinity" | "-Infinity") {
                    return Ok(Value::Number(Number(token.to_owned())));
                }
                scalar(token)
            }
        }
    }
}
/// A strict JSON literal or number filling the whole token.
fn scalar(token: &str) -> Result<Value, String> {
    let literal = |word: &str, value: Value| match token.strip_prefix(word) {
        Some("") => Ok(value),
        Some(_) => Err("trailing bytes".to_owned()),
        None => Err("literal".to_owned()),
    };
    match token.as_bytes().first() {
        None => Err("unexpected end".into()),
        Some(b'n') => literal("null", Value::Null),
        Some(b't') => literal("true", Value::Bool(true)),
        Some(b'f') => literal("false", Value::Bool(false)),
        Some(b'-' | b'0'..=b'9') => {
            number_end(token.as_bytes()).map(|()| Value::Number(Number(token.to_owned())))
        }
        Some(_) => Err("invalid value".into()),
    }
}
/// RFC 8259 number syntax: an optional minus, an integer without leading
/// zeros, then an optional fraction and exponent.
fn number_end(bytes: &[u8]) -> Result<(), String> {
    let digits = |from: usize| {
        from + bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut pos = usize::from(bytes.first() == Some(&b'-'));
    pos = match bytes.get(pos) {
        Some(b'0') => pos + 1,
        Some(b'1'..=b'9') => digits(pos + 1),
        _ => return Err("number".into()),
    };
    if bytes.get(pos) == Some(&b'.') {
        let end = digits(pos + 1);
        if end == pos + 1 {
            return Err("fraction".into());
        }
        pos = end;
    }
    if matches!(bytes.get(pos), Some(b'e' | b'E')) {
        pos += 1;
        if matches!(bytes.get(pos), Some(b'+' | b'-')) {
            pos += 1;
        }
        let end = digits(pos);
        if end == pos {
            return Err("exponent".into());
        }
        pos = end;
    }
    if pos == bytes.len() {
        Ok(())
    } else {
        Err("trailing bytes".into())
    }
}
pub fn from_slice(s: &[u8]) -> Result<Value, String> {
    from_str(std::str::from_utf8(s).map_err(|e| e.to_string())?)
}
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode())
    }
}
impl Index<&str> for Value {
    type Output = Self;
    fn index(&self, k: &str) -> &Self {
        static NULL: Value = Value::Null;
        self.get(k).unwrap_or(&NULL)
    }
}
impl IndexMut<&str> for Value {
    fn index_mut(&mut self, k: &str) -> &mut Self {
        if self.is_null() {
            *self = Self::Object(Object::default());
        }
        let o = self.as_object_mut().expect("object assignment");
        if o.get(k).is_none() {
            o.insert(k.into(), Self::Null);
        }
        o.get_mut(k).unwrap()
    }
}
impl Index<usize> for Value {
    type Output = Self;
    fn index(&self, k: usize) -> &Self {
        static NULL: Value = Value::Null;
        self.as_array().and_then(|a| a.get(k)).unwrap_or(&NULL)
    }
}
impl PartialEq<&str> for Value {
    fn eq(&self, s: &&str) -> bool {
        self.as_pystr().is_some_and(|v| v == *s)
    }
}
impl PartialEq<str> for Value {
    fn eq(&self, s: &str) -> bool {
        self.as_pystr().is_some_and(|v| v == s)
    }
}
impl PartialEq<bool> for Value {
    fn eq(&self, b: &bool) -> bool {
        matches!(self,Self::Bool(v) if v==b)
    }
}
impl PartialEq<bool> for &Value {
    fn eq(&self, b: &bool) -> bool {
        **self == *b
    }
}

/// Construction only; decoding preserves exact numbers and Python string units.
pub trait ToValue {
    fn to_value(&self) -> Value;
}
pub fn value(v: &(impl ToValue + ?Sized)) -> Value {
    v.to_value()
}
impl ToValue for Value {
    fn to_value(&self) -> Value {
        self.clone()
    }
}
impl<T: ToValue + ?Sized> ToValue for &T {
    fn to_value(&self) -> Value {
        T::to_value(*self)
    }
}
impl ToValue for str {
    fn to_value(&self) -> Value {
        Value::String(self.into())
    }
}
impl ToValue for String {
    fn to_value(&self) -> Value {
        Value::String(self.clone().into())
    }
}
impl ToValue for Cow<'_, str> {
    fn to_value(&self) -> Value {
        Value::String(self.to_string().into())
    }
}
impl ToValue for bool {
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
}
impl<T: ToValue> ToValue for Option<T> {
    fn to_value(&self) -> Value {
        self.as_ref().map_or(Value::Null, ToValue::to_value)
    }
}
impl<T: ToValue> ToValue for Vec<T> {
    fn to_value(&self) -> Value {
        Value::Array(self.iter().map(ToValue::to_value).collect())
    }
}
impl<T: ToValue, const N: usize> ToValue for [T; N] {
    fn to_value(&self) -> Value {
        Value::Array(self.iter().map(ToValue::to_value).collect())
    }
}
impl<T: ToValue + Ord> ToValue for BTreeSet<T> {
    fn to_value(&self) -> Value {
        Value::Array(self.iter().map(ToValue::to_value).collect())
    }
}
macro_rules! numbers{($($t:ty),*)=>{$(impl ToValue for $t{fn to_value(&self)->Value{Value::Number(Number(self.to_string()))}})*};}
numbers!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);
impl ToValue for f64 {
    fn to_value(&self) -> Value {
        if self.is_finite() {
            Value::Number(Number(serde_json::to_string(self).expect("finite float")))
        } else {
            Value::Null
        }
    }
}

#[macro_export]
macro_rules! json {
    (null)=>{$crate::value::Value::Null};
    ([])=>{$crate::value::Value::Array(Vec::new())};
    ([$($v:expr),* $(,)?])=>{$crate::value::Value::Array(vec![$($crate::value::value(&$v)),*])};
    ({$($fields:tt)*})=>{{let mut object=$crate::value::Object::default();$crate::json!(@object object; $($fields)* ,);$crate::value::Value::Object(object)}};
    (@object $o:ident; ,)=>{};
    (@object $o:ident;)=>{};
    (@object $o:ident; $k:literal : null, $($rest:tt)*)=>{{$o.insert($k.into(),$crate::value::Value::Null);$crate::json!(@object $o; $($rest)*);}};
    (@object $o:ident; $k:literal : {$($v:tt)*}, $($rest:tt)*)=>{{$o.insert($k.into(),$crate::json!({$($v)*}));$crate::json!(@object $o; $($rest)*);}};
    (@object $o:ident; $k:literal : [$($v:tt)*], $($rest:tt)*)=>{{$o.insert($k.into(),$crate::json!([$($v)*]));$crate::json!(@object $o; $($rest)*);}};
    (@object $o:ident; $k:literal : $v:expr, $($rest:tt)*)=>{{$o.insert($k.into(),$crate::value::value(&$v));$crate::json!(@object $o; $($rest)*);}};
    ($v:expr)=>{$crate::value::value(&$v)};
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_keys_and_deep_containers_keep_previous_admission() {
        let input = r#"{"z":1,"a":2,"z":3}"#;
        assert_eq!(from_str(input).unwrap().encode(), r#"{"z":3,"a":2}"#);
        for depth in [63, 64, 65, 70, 120, 127, 128, 129] {
            for input in [
                format!("{}0{}", "[".repeat(depth), "]".repeat(depth)),
                format!("{}0{}", "{\"z\":".repeat(depth), "}".repeat(depth)),
            ] {
                let previous = serde_json::from_str::<serde_json::Value>(&input);
                let current = from_str(&input);
                assert_eq!(current.is_ok(), previous.is_ok(), "depth {depth}");
                if let Ok(value) = current {
                    assert_eq!(value.encode(), input);
                }
            }
        }
    }
    #[test]
    fn container_fallback_keeps_scalar_and_syntax_validation() {
        for input in [
            r#"{"x":1,"x":2,"bad":01}"#,
            r#"{"x":1,"x":2,"bad":"\uZZZZ"}"#,
            r#"{"x":1,"x":2,}"#,
            r#"{"x":1,"x":2,"bad":[1,]}"#,
        ] {
            assert!(from_str(input).is_err(), "{input}");
        }
        let input = r#"{"z":18446744073709551617,"a":{"$serde_json::private::Number":"not-a-number"},"z":-9223372036854775809}"#;
        assert_eq!(
            from_str(input).unwrap().encode(),
            r#"{"z":-9223372036854775809,"a":{"$serde_json::private::Number":"not-a-number"}}"#
        );
    }
    #[test]
    fn scalar_tokens_keep_strict_json_admission() {
        for token in [
            "0", "-0", "7", "-12", "0.5", "-1.25", "1e5", "1E+5", "2e-3", "-0.0E0", "null", "true",
            "false",
        ] {
            assert_eq!(from_str(token).unwrap().encode(), token);
            let array = format!("[ {token} ,{token}]");
            assert_eq!(
                from_str(&array).unwrap().encode(),
                format!("[{token},{token}]")
            );
        }
        for (input, reason) in [
            ("", "unexpected end"),
            ("[1,]", "unexpected end"),
            (r#"{"a":}"#, "unexpected end"),
            ("01", "trailing bytes"),
            ("-01", "trailing bytes"),
            ("1.5.2", "trailing bytes"),
            ("1e5e5", "trailing bytes"),
            ("nullx", "trailing bytes"),
            ("[true1]", "trailing bytes"),
            ("-", "number"),
            ("-x", "number"),
            ("-NaN", "number"),
            ("1.", "fraction"),
            ("1.e5", "fraction"),
            ("1e", "exponent"),
            ("1e+", "exponent"),
            ("[1E-]", "exponent"),
            ("nul", "literal"),
            ("True", "invalid value"),
            ("+1", "invalid value"),
            (".5", "invalid value"),
            ("[inf]", "invalid value"),
            ("\u{feff}1", "invalid value"),
            ("1 2", "trailing bytes"),
        ] {
            assert_eq!(from_str(input), Err(reason.to_owned()), "{input}");
        }
    }
    #[test]
    fn container_fallback_indexes_keys_like_object_insert() {
        let key_text = [r"\ud800", r"\udfff", r"�", r"😀", "k", "K", "", "n"];
        let decode = |text: &str| match from_str(&format!(r#""{text}""#)) {
            Ok(Value::String(key)) => key,
            other => panic!("{text}: {other:?}"),
        };
        let number = |text: String| Value::Number(Number(text));
        let (mut state, mut members, mut expected) = (78u64, Vec::new(), Object::default());
        for i in 0..4000u64 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let pick = (state >> 33) % 600;
            let text = key_text
                .get(pick as usize)
                .map_or_else(|| format!("k{pick}"), |t| (*t).to_string());
            let key = decode(&text);
            let member = if i % 7 == 0 {
                let mut inner = Object::default();
                inner.insert(key.clone(), number(i.to_string()));
                inner.insert("n".into(), number("0".into()));
                inner.insert(key.clone(), number(format!("-{i}")));
                members.push(format!(r#""{text}":{{"{text}":{i},"n":0,"{text}":-{i}}}"#));
                Value::Object(inner)
            } else {
                members.push(format!(r#""{text}":{i}"#));
                number(i.to_string())
            };
            expected.insert(key, member);
        }
        let input = format!("{{{}}}", members.join(","));
        let expected = Value::Object(expected);
        let parsed = from_str(&input).unwrap();
        assert_eq!(parsed, expected);
        assert_eq!(parsed.encode(), expected.encode());
        let nested = from_str(&format!(r#"[{input},{{"a":[{input}],"a":{input}}}]"#)).unwrap();
        assert_eq!(nested[0], expected);
        assert_eq!(nested[1].as_object().unwrap().iter().count(), 1);
        assert_eq!(nested[1]["a"], expected);
    }
}

impl ToValue for PyString {
    fn to_value(&self) -> Value {
        Value::String(self.clone())
    }
}

#[cfg(test)]
mod surrogate_tests {
    use super::*;
    #[test]
    fn string_units_keys_pairing_and_replacement_scalar_are_distinct() {
        let input = r#"{"\ud800":"\udfff","\ufffd":"real","\ud800":"last","pair":"\ud83d\ude00","high":"\ud800x","low":"\udfff"}"#;
        let value = from_str(input).unwrap();
        assert_eq!(value.as_object().unwrap().iter().count(), 5);
        assert_eq!(value["\u{fffd}"], "real");
        assert_eq!(value["pair"], "😀");
        assert_ne!(value["low"], "\u{fffd}");
        assert_eq!(
            value.encode(),
            "{\"\\ud800\":\"last\",\"�\":\"real\",\"pair\":\"😀\",\"high\":\"\\ud800x\",\"low\":\"\\udfff\"}"
        );
        let ascii = value.pretty(true);
        assert!(ascii.contains(r"\ud83d\ude00"));
        assert!(ascii.contains(r"\ufffd"));
        assert_eq!(from_str(&ascii).unwrap(), value);
    }
}
