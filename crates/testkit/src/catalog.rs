use crate::Rng;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntheticPhoto {
    pub id: u64,
    /// Seconds since the Unix epoch.
    pub taken: i64,
    pub device: u16,
    pub width: u32,
    pub height: u32,
}

/// Photos taken in bursts over about ten years, which gives realistic clusters:
/// many small days and a few very large ones.
pub fn synthetic_catalog(count: usize, devices: u16, seed: u64) -> Vec<SyntheticPhoto> {
    const START: i64 = 1_420_070_400; // 2015-01-01
    const SPAN: u64 = 10 * 365 * 86_400;
    let mut rng = Rng(seed);
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let mut taken = START + rng.below(SPAN) as i64;
        let device = rng.below(devices.max(1).into()) as u16;
        let burst = 1 + rng.below(20) * rng.below(20);
        for _ in 0..burst.min((count - out.len()) as u64) {
            taken += 1 + rng.below(90) as i64;
            let (width, height) = if rng.below(4) == 0 {
                (4000, 6000)
            } else {
                (6000, 4000)
            };
            out.push(SyntheticPhoto {
                id: out.len() as u64,
                taken,
                device,
                width,
                height,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_reproducible_and_exact() {
        let a = synthetic_catalog(10_000, 5, 7);
        assert_eq!(a.len(), 10_000);
        assert_eq!(a, synthetic_catalog(10_000, 5, 7));
        assert!(a.iter().all(|p| p.device < 5));
    }
}
