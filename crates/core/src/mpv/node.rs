use std::{
    ffi::{CString, c_char, c_int, c_void},
    ptr,
};

use serde::{Deserialize, Serialize};

use super::ffi::{self, RawNode, RawNodeList, RawValue};

/// A value of an mpv property.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Node {
    #[default]
    None,
    Flag(bool),
    Int(i64),
    Double(f64),
    String(String),
    Array(Vec<Node>),
    Map(Vec<(String, Node)>),
}

impl Node {
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Flag(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// Any number; mpv sends whole doubles as either type.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(value) => Some(*value as f64),
            Self::Double(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    /// The items of an array, or nothing for any other value.
    pub fn items(&self) -> &[Node] {
        match self {
            Self::Array(items) => items,
            _ => &[],
        }
    }

    /// The entry of a map, or `Node::None`.
    pub fn get(&self, key: &str) -> &Node {
        match self {
            Self::Map(entries) => entries.iter().find(|(name, _)| name == key).map_or(&Node::None, |(_, value)| value),
            _ => &Node::None,
        }
    }

    /// Copies a node that mpv owns.
    ///
    /// # Safety
    /// `raw` has to be a valid node.
    pub(super) unsafe fn from_raw(raw: &RawNode) -> Self {
        // SAFETY: the format says which union field is set, and mpv's pointers are valid.
        unsafe {
            match raw.format {
                ffi::FORMAT_STRING => Self::String(super::text(raw.value.string)),
                ffi::FORMAT_FLAG => Self::Flag(raw.value.flag != 0),
                ffi::FORMAT_INT64 => Self::Int(raw.value.int64),
                ffi::FORMAT_DOUBLE => Self::Double(raw.value.double),
                ffi::FORMAT_NODE_ARRAY => {
                    let list = &*raw.value.list;
                    Self::Array((0..list.num as usize).map(|i| Self::from_raw(&*list.values.add(i))).collect())
                }
                ffi::FORMAT_NODE_MAP => {
                    let list = &*raw.value.list;
                    Self::Map(
                        (0..list.num as usize)
                            .map(|i| (super::text(*list.keys.add(i)), Self::from_raw(&*list.values.add(i))))
                            .collect(),
                    )
                }
                _ => Self::None,
            }
        }
    }

    /// Lends the value to C for the duration of `run`.
    pub(super) fn with_raw<R>(&self, run: impl FnOnce(*mut c_void) -> R) -> R {
        let mut arena = Arena::default();
        let mut raw = arena.node(self);
        run(ptr::from_mut(&mut raw).cast())
    }
}

/// Owns everything a raw node points to.
#[derive(Default)]
struct Arena {
    strings: Vec<CString>,
    // Boxed, so that growing the outer vectors never moves what C points to.
    values: Vec<Box<[RawNode]>>,
    keys: Vec<Box<[*mut c_char]>>,
    #[expect(clippy::vec_box, reason = "C keeps pointers to the lists")]
    lists: Vec<Box<RawNodeList>>,
}

impl Arena {
    fn string(&mut self, text: &str) -> *mut c_char {
        // A string with a NUL inside cannot be passed to C, so it ends there.
        let text = CString::new(text.split('\0').next().unwrap_or_default()).unwrap_or_default();
        let pointer = text.as_ptr().cast_mut();
        self.strings.push(text);
        pointer
    }

    fn list(&mut self, values: Vec<RawNode>, keys: Vec<*mut c_char>) -> RawValue {
        let (mut values, mut keys) = (values.into_boxed_slice(), keys.into_boxed_slice());
        let mut list = Box::new(RawNodeList {
            num: values.len() as c_int,
            values: values.as_mut_ptr(),
            keys: if keys.is_empty() { ptr::null_mut() } else { keys.as_mut_ptr() },
        });
        let pointer = ptr::from_mut(&mut *list);
        self.values.push(values);
        self.keys.push(keys);
        self.lists.push(list);
        RawValue { list: pointer }
    }

    fn node(&mut self, node: &Node) -> RawNode {
        let (format, value) = match node {
            Node::None => return RawNode::default(),
            Node::Flag(value) => (ffi::FORMAT_FLAG, RawValue { flag: (*value).into() }),
            Node::Int(value) => (ffi::FORMAT_INT64, RawValue { int64: *value }),
            Node::Double(value) => (ffi::FORMAT_DOUBLE, RawValue { double: *value }),
            Node::String(value) => (ffi::FORMAT_STRING, RawValue { string: self.string(value) }),
            Node::Array(items) => {
                let values = items.iter().map(|item| self.node(item)).collect();
                (ffi::FORMAT_NODE_ARRAY, self.list(values, Vec::new()))
            }
            Node::Map(entries) => {
                let keys = entries.iter().map(|(key, _)| self.string(key)).collect();
                let values = entries.iter().map(|(_, value)| self.node(value)).collect();
                (ffi::FORMAT_NODE_MAP, self.list(values, keys))
            }
        };
        RawNode { value, format }
    }
}

impl From<bool> for Node {
    fn from(value: bool) -> Self {
        Self::Flag(value)
    }
}

impl From<i64> for Node {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for Node {
    fn from(value: f64) -> Self {
        Self::Double(value)
    }
}

impl From<&str> for Node {
    fn from(value: &str) -> Self {
        Self::String(value.into())
    }
}

impl From<String> for Node {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl<T: Into<Node>> From<Vec<T>> for Node {
    fn from(values: Vec<T>) -> Self {
        Self::Array(values.into_iter().map(Into::into).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_survive_the_trip_through_c() {
        let node = Node::Map(vec![
            ("list".into(), Node::Array(vec![Node::Int(-7), Node::Double(0.5), Node::Flag(true), Node::None])),
            ("name".into(), Node::String("Größe".into())),
            ("empty".into(), Node::Array(vec![])),
        ]);
        // SAFETY: `with_raw` passes a valid node.
        let copy = node.with_raw(|raw| unsafe { Node::from_raw(&*raw.cast::<RawNode>()) });
        assert_eq!(copy, node);
        assert_eq!(copy.get("list").items()[0].as_f64(), Some(-7.0));
        assert_eq!(copy.get("missing"), &Node::None);
    }
}
