//! Splits words into the pieces that CLIP knows, as its makers do it: letters are joined to
//! longer pieces in the order of a list that comes with the model.

use std::collections::HashMap;

const START: i32 = 49_406;
const END: i32 = 49_407;
/// The model takes no more, with the start and the end.
const MOST: usize = 77;
/// Pieces that are made from two others.
const MERGES: usize = 49_152 - 256 - 2;

pub struct Words {
    /// How soon two pieces are joined, and the number of what they become.
    merges: HashMap<(i32, i32), usize>,
    /// The number of the piece of one byte.
    bytes: [i32; 256],
}

/// Bytes that can be printed stand for themselves. The others get the characters after 255.
fn letters() -> ([char; 256], [i32; 256]) {
    let printed = |b: u32| matches!(b, 33..=126 | 161..=172 | 174..=255);
    let mut letters = ['\0'; 256];
    let mut numbers = [0; 256];
    let mut order: Vec<u32> = (0..256).filter(|b| printed(*b)).collect();
    order.extend((0..256).filter(|b| !printed(*b)));
    let mut other = 256;
    for (number, &byte) in order.iter().enumerate() {
        let letter = match printed(byte) {
            true => byte,
            false => {
                other += 1;
                other - 1
            }
        };
        letters[byte as usize] = char::from_u32(letter).unwrap_or('?');
        numbers[byte as usize] = number as i32;
    }
    (letters, numbers)
}

impl Words {
    /// `None` if it is not the list.
    pub fn new(list: &str) -> Option<Self> {
        let (letters, bytes) = letters();
        // The pieces of one byte, at the end of a word or not, have the first numbers.
        let mut known: HashMap<String, i32> = HashMap::new();
        for byte in 0..256 {
            let letter = letters[byte].to_string();
            known.insert(format!("{letter}</w>"), bytes[byte] + 256);
            known.insert(letter, bytes[byte]);
        }
        let mut merges = HashMap::new();
        // The first line only says what the file is.
        for (rank, line) in list.lines().skip(1).take(MERGES).enumerate() {
            let (a, b) = line.split_once(' ')?;
            let number = 512 + rank as i32;
            merges.insert((*known.get(a)?, *known.get(b)?), rank);
            known.insert(format!("{a}{b}"), number);
        }
        (merges.len() == MERGES).then_some(Self { merges, bytes })
    }

    /// The numbers for the model, with its start and end.
    pub fn split(&self, text: &str) -> Vec<i32> {
        let mut out = vec![START];
        let text = text.to_lowercase();
        let mut word = String::new();
        let mut words = Vec::new();
        // Words of letters, single digits, and runs of everything else.
        let kind = |c: char| match c {
            c if c.is_alphabetic() => 1,
            c if c.is_numeric() => 2,
            c if c.is_whitespace() => 0,
            _ => 3,
        };
        let mut before = 0;
        for c in text.chars() {
            let now = kind(c);
            if (now != before || now == 2) && !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            if now != 0 {
                word.push(c);
            }
            before = now;
        }
        words.extend((!word.is_empty()).then_some(word));
        for word in words {
            self.pieces(&word, &mut out);
            if out.len() >= MOST {
                break;
            }
        }
        out.truncate(MOST - 1);
        out.push(END);
        out
    }

    fn pieces(&self, word: &str, out: &mut Vec<i32>) {
        // Longer ones are no words, and joining them would take long.
        let bytes: Vec<u8> = word.bytes().take(200).collect();
        let last = bytes.len().saturating_sub(1);
        let mut pieces: Vec<i32> = bytes
            .iter()
            .enumerate()
            .map(|(at, &b)| self.bytes[b as usize] + if at == last { 256 } else { 0 })
            .collect();
        // The pair that is joined soonest, until none is left.
        while let Some((rank, a, b)) = pieces
            .windows(2)
            .filter_map(|pair| Some((*self.merges.get(&(pair[0], pair[1]))?, pair[0], pair[1])))
            .min()
        {
            let mut at = 0;
            while at + 1 < pieces.len() {
                if (pieces[at], pieces[at + 1]) == (a, b) {
                    pieces[at] = 512 + rank as i32;
                    pieces.remove(at + 1);
                }
                at += 1;
            }
        }
        out.extend(pieces);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_list_there_is_nothing() {
        assert!(Words::new("").is_none());
        assert!(Words::new("#version\nq z\n").is_none());
    }

    /// Needs the list of the model, which is not here.
    #[test]
    fn words_are_split_as_its_makers_split_them() {
        let Some(folder) = std::env::var_os("MEMORIES_CLIP") else {
            return;
        };
        let list = std::path::Path::new(&folder).join("clip-merges.txt");
        let words = Words::new(&std::fs::read_to_string(list).unwrap()).unwrap();
        assert_eq!(
            words.split("A photo of a  CAT"),
            [49406, 320, 1125, 539, 320, 2368, 49407]
        );
        assert_eq!(words.split(&"word ".repeat(200)).len(), MOST);
    }
}
