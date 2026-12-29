/// Compact Bloom filter using double hashing (FNV-1a + SplitMix64) for fast SSTable negative lookups.
#[derive(Debug, Clone)]
pub struct BloomFilter {
    bits: Vec<u8>,
    bit_len: usize,
    k: u8,
}

impl BloomFilter {
    /// Build a Bloom filter sized for keys with bits_per_key bits per entry.
    pub fn build(keys: &[&[u8]], bits_per_key: usize) -> Self {
        let bits_per_key = bits_per_key.max(4);
        let bit_len = (keys.len().max(1) * bits_per_key).max(64);
        let byte_len = bit_len.div_ceil(8);
        let actual_bits = byte_len * 8;
        let k = (((bits_per_key as f64) * std::f64::consts::LN_2).round() as u8).clamp(1, 30);

        let mut filter = Self {
            bits: vec![0u8; byte_len],
            bit_len: actual_bits,
            k,
        };
        for key in keys {
            filter.insert(key);
        }
        filter
    }

    fn insert(&mut self, key: &[u8]) {
        let (h1, h2) = hash_pair(key);
        for i in 0..self.k as u64 {
            let pos = (h1.wrapping_add(i.wrapping_mul(h2)) as usize) % self.bit_len;
            self.bits[pos / 8] |= 1 << (pos % 8);
        }
    }

    /// Returns false if the key is definitely absent; true if it may be present.
    pub fn may_contain(&self, key: &[u8]) -> bool {
        if self.bit_len == 0 {
            return true;
        }
        let (h1, h2) = hash_pair(key);
        for i in 0..self.k as u64 {
            let pos = (h1.wrapping_add(i.wrapping_mul(h2)) as usize) % self.bit_len;
            if (self.bits[pos / 8] & (1 << (pos % 8))) == 0 {
                return false;
            }
        }
        true
    }

    /// Serialize as [k: u8][bits...].
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + self.bits.len());
        out.push(self.k);
        out.extend_from_slice(&self.bits);
        out
    }

    /// Deserialize from bytes produced by to_bytes.
    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 2 {
            return None;
        }
        let k = data[0];
        let bits = data[1..].to_vec();
        let bit_len = bits.len() * 8;
        Some(Self { bits, bit_len, k })
    }
}

fn hash_pair(key: &[u8]) -> (u64, u64) {
    let mut h1: u64 = 0xcbf29ce484222325;
    for &b in key {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x100000001b3);
    }
    let mut h2 = h1.wrapping_add(0x9e3779b97f4a7c15);
    h2 = (h2 ^ (h2 >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    h2 = (h2 ^ (h2 >> 27)).wrapping_mul(0x94d049bb133111eb);
    h2 ^= h2 >> 31;
    (h1, h2 | 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bloom_filter_zero_false_negatives_and_low_fp() {
        let owned: Vec<Vec<u8>> = (0..1000u32)
            .map(|i| format!("key-{i:06}").into_bytes())
            .collect();
        let refs: Vec<&[u8]> = owned.iter().map(|v| v.as_slice()).collect();
        let bf = BloomFilter::build(&refs, 10);

        for k in &refs {
            assert!(bf.may_contain(k));
        }

        let mut fp = 0;
        for i in 1000..2000u32 {
            let k = format!("key-{i:06}");
            if bf.may_contain(k.as_bytes()) {
                fp += 1;
            }
        }
        assert!(fp < 30, "false positive count too high: {fp}/1000");

        let encoded = bf.to_bytes();
        let decoded = BloomFilter::from_bytes(&encoded).unwrap();
        assert!(decoded.may_contain(b"key-000042"));
    }
}
