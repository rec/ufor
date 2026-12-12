//! Count JSON values before allocating them and reject duplicate object members.

use super::{MAX_DOCUMENT_DEPTH, MAX_DOCUMENT_VALUES};
use crate::error::Error;
use serde::de::{DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Deserializer, Map, Value};
use std::fmt;

pub(super) fn parse(text: &str) -> Result<Value, Error> {
    let mut decoder = Deserializer::from_str(text);
    let mut count = 0;
    let value = Node {
        depth: 0,
        count: &mut count,
    }
    .deserialize(&mut decoder);
    if count > MAX_DOCUMENT_VALUES {
        return Err(Error::Limit("document values or depth"));
    }
    value
        .and_then(|v| decoder.end().map(|()| v))
        .map_err(|e| Error::Invalid(e.to_string()))
}

struct Node<'a> {
    depth: usize,
    count: &'a mut usize,
}

impl Node<'_> {
    fn child(&mut self) -> Node<'_> {
        Node {
            depth: self.depth + 1,
            count: self.count,
        }
    }
}

impl<'de> DeserializeSeed<'de> for Node<'_> {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(self, decoder: D) -> Result<Value, D::Error> {
        *self.count += 1;
        if self.depth > MAX_DOCUMENT_DEPTH || *self.count > MAX_DOCUMENT_VALUES {
            *self.count = MAX_DOCUMENT_VALUES + 1;
            return Err(D::Error::custom("document values or depth"));
        }
        decoder.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Node<'_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut input: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = input.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(A::Error::custom("duplicate JSON key"));
            }
            object.insert(key, input.next_value_seed(self.child())?);
        }
        Ok(Value::Object(object))
    }

    fn visit_seq<A: SeqAccess<'de>>(mut self, mut input: A) -> Result<Value, A::Error> {
        let mut array = Vec::new();
        while let Some(item) = input.next_element_seed(self.child())? {
            array.push(item);
        }
        Ok(Value::Array(array))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
}
