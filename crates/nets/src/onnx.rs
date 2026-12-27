//! Reads models in the format ONNX, which is made of protocol buffers: numbered fields, each
//! a number or a piece of bytes. Damaged files give `None`.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Values {
    Real(Vec<f32>),
    Whole(Vec<i64>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub values: Values,
}

impl Tensor {
    pub fn real(&self) -> Option<&[f32]> {
        match &self.values {
            Values::Real(values) => Some(values),
            Values::Whole(_) => None,
        }
    }

    pub fn whole(&self) -> Option<&[i64]> {
        match &self.values {
            Values::Whole(values) => Some(values),
            Values::Real(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Attribute {
    Real(f32),
    Whole(i64),
    Text(String),
    Wholes(Vec<i64>),
    Tensor(Tensor),
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub op: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    attributes: HashMap<String, Attribute>,
}

impl Node {
    pub fn whole(&self, name: &str, usual: i64) -> i64 {
        match self.attributes.get(name) {
            Some(Attribute::Whole(value)) => *value,
            _ => usual,
        }
    }

    pub fn real(&self, name: &str, usual: f32) -> f32 {
        match self.attributes.get(name) {
            Some(Attribute::Real(value)) => *value,
            _ => usual,
        }
    }

    pub fn text(&self, name: &str) -> &str {
        match self.attributes.get(name) {
            Some(Attribute::Text(value)) => value,
            _ => "",
        }
    }

    pub fn wholes(&self, name: &str) -> Option<&[i64]> {
        match self.attributes.get(name) {
            Some(Attribute::Wholes(value)) => Some(value),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct Graph {
    /// Each comes after those whose results it needs.
    pub nodes: Vec<Node>,
    pub known: HashMap<String, Tensor>,
    pub input: String,
    pub outputs: Vec<String>,
}

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Four([u8; 4]),
}

impl<'a> Field<'a> {
    fn bytes(&self) -> Option<&'a [u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    fn number(&self) -> Option<i64> {
        match self {
            Self::Number(number) => Some(*number as i64),
            _ => None,
        }
    }

    fn text(&self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }
}

fn number(data: &mut &[u8]) -> Option<u64> {
    let mut out = 0u64;
    for i in 0..10 {
        let (first, rest) = data.split_first()?;
        *data = rest;
        out |= ((first & 0x7F) as u64).checked_shl(7 * i)?;
        if first & 0x80 == 0 {
            return Some(out);
        }
    }
    None
}

/// All fields with their numbers.
fn fields(mut data: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let key = number(&mut data)?;
        let field = match key & 7 {
            0 => Field::Number(number(&mut data)?),
            2 => {
                let length = usize::try_from(number(&mut data)?).ok()?;
                let (own, rest) = data.split_at_checked(length)?;
                data = rest;
                Field::Bytes(own)
            }
            5 => {
                let (own, rest) = data.split_first_chunk::<4>()?;
                data = rest;
                Field::Four(*own)
            }
            1 => {
                data = data.get(8..)?;
                continue;
            }
            _ => return None,
        };
        out.push((key >> 3, field));
    }
    Some(out)
}

/// Numbers that are each a field, or all of them in one.
fn numbers(field: &Field, out: &mut Vec<i64>) -> Option<()> {
    match field {
        Field::Number(number) => out.push(*number as i64),
        Field::Bytes(mut bytes) => {
            while !bytes.is_empty() {
                out.push(number(&mut bytes)? as i64);
            }
        }
        Field::Four(_) => return None,
    }
    Some(())
}

fn tensor(data: &[u8]) -> Option<(String, Tensor)> {
    const REAL: i64 = 1;
    const SMALL: i64 = 3;
    const WHOLE: i64 = 7;
    let (mut name, mut shape, mut kind) = (String::new(), Vec::new(), 0);
    let (mut raw, mut reals, mut wholes) = (None, Vec::new(), Vec::new());
    for (id, field) in fields(data)? {
        match id {
            1 => numbers(&field, &mut shape)?,
            2 => kind = field.number()?,
            4 => match field {
                Field::Four(four) => reals.push(f32::from_le_bytes(four)),
                _ => reals.extend(four_each(field.bytes()?)),
            },
            5 | 7 => numbers(&field, &mut wholes)?,
            8 => name = field.text()?,
            9 => raw = field.bytes(),
            // Kept in another file.
            13 | 14 => return None,
            _ => {}
        }
    }
    let shape: Vec<usize> = shape
        .into_iter()
        .map(|side| usize::try_from(side).ok())
        .collect::<Option<_>>()?;
    let values = match (kind, raw) {
        (REAL, Some(raw)) => Values::Real(four_each(raw)),
        (REAL, None) => Values::Real(reals),
        (SMALL, Some(raw)) => Values::Whole(raw.iter().map(|b| (*b as i8).into()).collect()),
        (WHOLE, Some(raw)) => {
            let eight = raw.as_chunks::<8>().0.iter();
            Values::Whole(eight.map(|b| i64::from_le_bytes(*b)).collect())
        }
        (SMALL | WHOLE, None) => Values::Whole(wholes),
        _ => return None,
    };
    let count = shape
        .iter()
        .try_fold(1usize, |all, side| all.checked_mul(*side))?;
    let have = match &values {
        Values::Real(values) => values.len(),
        Values::Whole(values) => values.len(),
    };
    (count == have).then_some((name, Tensor { shape, values }))
}

fn four_each(bytes: &[u8]) -> Vec<f32> {
    let four = bytes.as_chunks::<4>().0.iter();
    four.map(|b| f32::from_le_bytes(*b)).collect()
}

fn node(data: &[u8]) -> Option<Node> {
    let mut out = Node::default();
    for (id, field) in fields(data)? {
        match id {
            1 => out.inputs.push(field.text()?),
            2 => out.outputs.push(field.text()?),
            4 => out.op = field.text()?,
            5 => {
                let (mut name, mut found, mut wholes) = (String::new(), None, Vec::new());
                for (id, field) in fields(field.bytes()?)? {
                    match (id, &field) {
                        (1, _) => name = field.text()?,
                        (2, Field::Four(four)) => {
                            found = Some(Attribute::Real(f32::from_le_bytes(*four)));
                        }
                        (3, _) => found = Some(Attribute::Whole(field.number()?)),
                        (4, _) => found = field.text().map(Attribute::Text),
                        (5, _) => found = Some(Attribute::Tensor(tensor(field.bytes()?)?.1)),
                        (8, _) => numbers(&field, &mut wholes)?,
                        _ => {}
                    }
                }
                if let Some(found) = found {
                    out.attributes.insert(name, found);
                } else if !wholes.is_empty() {
                    out.attributes.insert(name, Attribute::Wholes(wholes));
                }
            }
            _ => {}
        }
    }
    Some(out)
}

impl Graph {
    pub fn read(model: &[u8]) -> Option<Self> {
        let whole = fields(model)?;
        let graph = whole.iter().find(|(id, _)| *id == 7)?.1.bytes()?;
        let mut out = Self::default();
        let mut inputs = Vec::new();
        for (id, field) in fields(graph)? {
            let name = |field: &Field| -> Option<String> {
                let own = fields(field.bytes()?)?;
                own.iter().find(|(id, _)| *id == 1)?.1.text()
            };
            match id {
                1 => out.nodes.push(node(field.bytes()?)?),
                5 => {
                    let (name, tensor) = tensor(field.bytes()?)?;
                    out.known.insert(name, tensor);
                }
                11 => inputs.push(name(&field)?),
                12 => out.outputs.push(name(&field)?),
                _ => {}
            }
        }
        inputs.retain(|name| !out.known.contains_key(name));
        out.input = inputs.into_iter().next()?;
        out.simplify()?;
        Some(out)
    }

    /// What does not depend on the picture is done once, here.
    fn simplify(&mut self) -> Option<()> {
        let mut same: HashMap<String, String> = HashMap::new();
        let mut left = Vec::new();
        for mut node in std::mem::take(&mut self.nodes) {
            for input in &mut node.inputs {
                if let Some(other) = same.get(input) {
                    input.clone_from(other);
                }
            }
            let output = node.outputs.first()?.clone();
            match node.op.as_str() {
                "Constant" => {
                    let Some(Attribute::Tensor(value)) = node.attributes.remove("value") else {
                        return None;
                    };
                    self.known.insert(output, value);
                }
                // The latter is only for training.
                "Identity" | "Dropout" => drop(same.insert(output, node.inputs.first()?.clone())),
                "DequantizeLinear" => {
                    let [small, scale, ..] = &node.inputs[..] else {
                        return None;
                    };
                    let (small, scale) = (self.known.get(small)?, self.known.get(scale)?);
                    let zeros = node.inputs.get(2).and_then(|name| self.known.get(name));
                    if zeros.is_some_and(|z| z.whole().is_none_or(|z| z.iter().any(|z| *z != 0))) {
                        return None;
                    }
                    let axis = usize::try_from(node.whole("axis", 1)).ok()?;
                    let scales = scale.real()?;
                    let after: usize = small.shape.get(axis + 1..)?.iter().product();
                    let side = *small.shape.get(axis)?;
                    if scales.len() != side || after == 0 {
                        return None;
                    }
                    let values = small.whole()?.iter().enumerate();
                    let values = values.map(|(i, v)| *v as f32 * scales[i / after % side]);
                    let value = Tensor {
                        shape: small.shape.clone(),
                        values: Values::Real(values.collect()),
                    };
                    self.known.insert(output, value);
                }
                _ => left.push(node),
            }
        }
        for output in &mut self.outputs {
            if let Some(other) = same.get(output) {
                output.clone_from(other);
            }
        }
        self.nodes = left;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_model_is_no_model() {
        let model = include_bytes!("../../faces/models/yunet.onnx");
        let graph = Graph::read(model).unwrap();
        assert!(graph.nodes.len() > 80 && graph.outputs.len() == 12);
        assert!(graph.nodes.iter().all(|node| node.op != "Identity"));
        for end in (0..model.len()).step_by(997) {
            // Without a panic is enough.
            let _ = Graph::read(&model[..end]);
        }
        let mut broken = model.to_vec();
        for i in (0..broken.len()).step_by(101) {
            broken[i] ^= 0x55;
        }
        let _ = Graph::read(&broken);
    }
}
