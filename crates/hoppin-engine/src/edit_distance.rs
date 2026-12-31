//! Levenshtein distance from one text to many, 64 characters at a time
//! (Myers 1999, in Hyyrö's block form).

const LONGEST: usize = 4096;

/// A text prepared to be compared with others.
pub(crate) struct Pattern<C> {
    text: Vec<C>,
    blocks: usize,
    /// For each character of the text, `blocks` words of where it stands.
    at: Positions,
    masks: Vec<u64>,
}

impl<C: Copy + Eq + Into<u32>> Pattern<C> {
    pub(crate) fn new(text: &[C]) -> Self {
        // A text so long that its masks would take much memory has none; it
        // is compared cell by cell.
        let masked = if text.len() > LONGEST { &[][..] } else { text };
        let blocks = masked.len().div_ceil(64);
        let mut at = Positions::new(masked.len());
        let mut masks = Vec::new();
        for (i, &c) in masked.iter().enumerate() {
            let start = at.get_or_insert(c.into(), || {
                masks.resize(masks.len() + blocks, 0u64);
                masks.len() - blocks
            });
            masks[start + i / 64] |= 1 << (i % 64);
        }
        Pattern {
            text: text.to_vec(),
            blocks,
            at,
            masks,
        }
    }

    pub(crate) fn text(&self) -> &[C] {
        &self.text
    }

    /// The number of edits that turn the prepared text into `other`.
    #[cfg(test)]
    pub(crate) fn distance(&self, other: &[C]) -> usize {
        self.distance_within(other, usize::MAX)
    }

    /// [`Pattern::distance`] where only a result up to `max` matters: for a
    /// larger distance any larger number may come back.
    pub(crate) fn distance_within(&self, other: &[C], max: usize) -> usize {
        let len = self.text.len();
        // The lengths alone differ by this many edits.
        if len.abs_diff(other.len()) > max {
            return max + 1;
        }
        if len > LONGEST {
            return if max < len / 2 {
                band(&self.text, other, max)
            } else {
                table(&self.text, other)
            };
        }
        // With few edits allowed in a long text, the cells near the diagonal
        // are less work than all of its blocks.
        if self.blocks >= 8 && max < self.blocks / 2 {
            return band(&self.text, other, max);
        }
        match self.blocks {
            0 => other.len(),
            1 => self.short(other, max),
            _ => self.long(other, max),
        }
    }

    fn short(&self, other: &[C], max: usize) -> usize {
        let (mut plus, mut minus) = (!0u64, 0u64);
        let mut score = self.text.len();
        let last = 1u64 << (score - 1);
        for (i, &c) in other.iter().enumerate() {
            let eq = self.at.get(c.into()).map_or(0, |start| self.masks[start]);
            let xv = eq | minus;
            let xh = ((eq & plus).wrapping_add(plus) ^ plus) | eq;
            let mut up = minus | !(xh | plus);
            let mut down = plus & xh;
            score += usize::from(up & last != 0);
            score -= usize::from(down & last != 0);
            up = (up << 1) | 1;
            down <<= 1;
            plus = down | !(xv | up);
            minus = up & xv;
            // Each character left can lower the score by one at most.
            if score > max.saturating_add(other.len() - i - 1) {
                break;
            }
        }
        score
    }

    fn long(&self, other: &[C], max: usize) -> usize {
        let mut columns = vec![(!0u64, 0u64); self.blocks];
        let mut score = self.text.len();
        let last = 1u64 << ((score - 1) % 64);
        for (i, &c) in other.iter().enumerate() {
            let start = self.at.get(c.into());
            // The difference along the top row is one per character.
            let mut carry: i8 = 1;
            for (block, (plus, minus)) in columns.iter_mut().enumerate() {
                let mut eq = start.map_or(0, |s| self.masks[s + block]);
                let xv = eq | *minus;
                if carry < 0 {
                    eq |= 1;
                }
                let xh = ((eq & *plus).wrapping_add(*plus) ^ *plus) | eq;
                let mut up = *minus | !(xh | *plus);
                let mut down = *plus & xh;
                if block + 1 == self.blocks {
                    score += usize::from(up & last != 0);
                    score -= usize::from(down & last != 0);
                }
                let out = i8::from(up >> 63 != 0) - i8::from(down >> 63 != 0);
                up <<= 1;
                down <<= 1;
                if carry > 0 {
                    up |= 1;
                } else if carry < 0 {
                    down |= 1;
                }
                *plus = down | !(xv | up);
                *minus = up & xv;
                carry = out;
            }
            // As in `short`.
            if score > max.saturating_add(other.len() - i - 1) {
                break;
            }
        }
        score
    }
}

/// Where each character's masks start: a small open-addressed table.
struct Positions {
    /// (character + 1, start); 0 marks a free slot.
    slots: Vec<(u32, usize)>,
}

impl Positions {
    fn new(characters: usize) -> Self {
        Positions {
            slots: vec![(0, 0); (characters * 2).next_power_of_two().max(32)],
        }
    }

    /// The slot holding `c`, or the free one where it goes.
    fn slot(&self, c: u32) -> usize {
        let mask = self.slots.len() - 1;
        let mut i = (c.wrapping_mul(0x9E37_79B1) >> 16) as usize & mask;
        while self.slots[i].0 != 0 && self.slots[i].0 != c + 1 {
            i = (i + 1) & mask;
        }
        i
    }

    fn get(&self, c: u32) -> Option<usize> {
        let (key, start) = self.slots[self.slot(c)];
        (key != 0).then_some(start)
    }

    fn get_or_insert(&mut self, c: u32, start: impl FnOnce() -> usize) -> usize {
        let i = self.slot(c);
        if self.slots[i].0 == 0 {
            self.slots[i] = (c + 1, start());
        }
        self.slots[i].1
    }
}

/// The table's cells within `max` of the diagonal; `max + 1` when the
/// distance is larger. `max` is less than the length of `a`.
fn band<C: Eq>(a: &[C], b: &[C], max: usize) -> usize {
    let over = max + 1;
    let mut line: Vec<usize> = (0..=b.len()).map(|j| j.min(over)).collect();
    for (i, x) in a.iter().enumerate() {
        let row = i + 1;
        let from = row.saturating_sub(max).max(1);
        let to = row.saturating_add(max).min(b.len());
        let mut diagonal = line[from - 1];
        let mut left = if from == 1 { row.min(over) } else { over };
        line[from - 1] = left;
        let mut least = left;
        for j in from..=to {
            let above = line[j];
            left = (diagonal + usize::from(*x != b[j - 1]))
                .min(above + 1)
                .min(left + 1)
                .min(over);
            diagonal = above;
            line[j] = left;
            least = least.min(left);
        }
        if least > max {
            return over;
        }
    }
    line[b.len()]
}

/// The textbook table, one row at a time.
fn table<C: Eq>(a: &[C], b: &[C]) -> usize {
    let mut line: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = line[0];
        line[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (diagonal + usize::from(x != y))
                .min(line[j] + 1)
                .min(line[j + 1] + 1);
            diagonal = line[j + 1];
            line[j + 1] = next;
        }
    }
    line[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_as_the_table_does() {
        const CHARS: [char; 8] = ['a', 'b', 'c', 'あ', 'ア', '株', '式', '公'];
        // xorshift: the same inputs every run.
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for round in 0..3000 {
            // Mostly short, some over one and two words.
            let size = [12, 12, 12, 70, 200][round % 5];
            let kinds = 2 + next(CHARS.len() - 1);
            let a: Vec<char> = (0..next(size)).map(|_| CHARS[next(kinds)]).collect();
            let mut b = a.clone();
            for _ in 0..next(5) {
                if next(2) == 0 && !b.is_empty() {
                    b.remove(next(b.len()));
                } else {
                    b.insert(next(b.len() + 1), CHARS[next(kinds)]);
                }
            }
            if next(3) == 0 {
                b = (0..next(size)).map(|_| CHARS[next(kinds)]).collect();
            }
            let pattern = Pattern::new(&a);
            let exact = table(&a, &b);
            assert_eq!(pattern.distance(&b), exact, "{a:?} {b:?}");
            let max = next(8);
            let within = pattern.distance_within(&b, max);
            assert_eq!(within.min(max + 1), exact.min(max + 1), "{a:?} {b:?} {max}");
        }
        for len in [63, 64, 65, 127, 128, 129] {
            let a = vec!['a'; len];
            let mut b = a.clone();
            b[len - 1] = 'b';
            b.push('c');
            assert_eq!(Pattern::new(&a).distance(&b), 2, "{len}");
        }
        for len in [449, 1000, LONGEST, LONGEST + 1] {
            let a: Vec<char> = (0..len).map(|_| CHARS[next(5)]).collect();
            let pattern = Pattern::new(&a);
            for edits in 0..12 {
                let mut b = a.clone();
                for _ in 0..edits {
                    match next(3) {
                        0 => {
                            b.remove(next(b.len()));
                        }
                        1 => b.insert(next(b.len() + 1), CHARS[next(5)]),
                        _ => {
                            let at = next(b.len());
                            b[at] = CHARS[next(5)];
                        }
                    }
                }
                let exact = table(&a, &b);
                for max in [0, 1, 3, 7, 31, 400] {
                    let within = pattern.distance_within(&b, max);
                    assert_eq!(within.min(max + 1), exact.min(max + 1), "{len} {max}");
                }
            }
        }
        let a = vec!['a'; LONGEST + 1];
        assert_eq!(Pattern::new(&a).distance(&a[3..]), 3);
    }
}
