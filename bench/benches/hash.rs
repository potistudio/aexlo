//! Benchmark for the 128-bit digest behind `AEGP_HashSuite1`.
//!
//! `crates/aexlo/src/suites/hash.rs` hashes plugin bytes with XXH3-128 into an
//! `AEGP_GUID`. This compares that against SHA-256, BLAKE3, and two seeded
//! `DefaultHasher` (SipHash) passes, each producing the same `[i32; 4]` shape,
//! for both `AEGP_CreateHashFromPtr` (create) and `AEGP_HashMixInPtr` (mix,
//! which also folds in the previous GUID).

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use sha2::{Digest, Sha256};
use std::hash::{DefaultHasher, Hasher};
use std::hint::black_box;

type Guid = [i32; 4];
type Candidate = (&'static str, fn(&[u8], Option<&Guid>) -> Guid);

fn words(bytes: &[u8]) -> Guid {
	let mut out = [0; 4];
	for (word, chunk) in out.iter_mut().zip(bytes[..16].as_chunks::<4>().0) {
		*word = i32::from_le_bytes(*chunk);
	}
	out
}

fn sha256(data: &[u8], prev: Option<&Guid>) -> Guid {
	let mut digest = Sha256::new();
	if let Some(prev) = prev {
		for word in prev {
			digest.update(word.to_le_bytes());
		}
	}
	digest.update(data);
	words(&digest.finalize())
}

fn blake3(data: &[u8], prev: Option<&Guid>) -> Guid {
	let mut hasher = blake3::Hasher::new();
	if let Some(prev) = prev {
		for word in prev {
			hasher.update(&word.to_le_bytes());
		}
	}
	hasher.update(data);
	words(hasher.finalize().as_bytes())
}

/// Mirrors `suites/hash.rs`: one-shot for create, streaming for mix.
fn xxh3(data: &[u8], prev: Option<&Guid>) -> Guid {
	let digest = match prev {
		None => xxhash_rust::xxh3::xxh3_128(data),
		Some(prev) => {
			let mut hasher = xxhash_rust::xxh3::Xxh3::new();
			for word in prev {
				hasher.update(&word.to_le_bytes());
			}
			hasher.update(data);
			hasher.digest128()
		}
	};
	words(&digest.to_le_bytes())
}

fn siphash(data: &[u8], prev: Option<&Guid>) -> Guid {
	let mut bytes = [0u8; 16];
	for (seed, half) in bytes.as_chunks_mut::<8>().0.iter_mut().enumerate() {
		let mut hasher = DefaultHasher::new();
		hasher.write_u8(seed as u8);
		if let Some(prev) = prev {
			for word in prev {
				hasher.write_i32(*word);
			}
		}
		hasher.write(data);
		*half = hasher.finish().to_le_bytes();
	}
	words(&bytes)
}

const CANDIDATES: [Candidate; 4] = [
	("sha256", sha256),
	("blake3", blake3),
	("xxh3_128", xxh3),
	("siphash_x2", siphash),
];

const SIZES: [usize; 7] = [16, 64, 256, 1024, 16 * 1024, 256 * 1024, 4 * 1024 * 1024];

fn label(size: usize) -> String {
	match size {
		s if s >= 1024 * 1024 => format!("{}MiB", s / (1024 * 1024)),
		s if s >= 1024 => format!("{}KiB", s / 1024),
		s => format!("{s}B"),
	}
}

fn hash(criterion: &mut Criterion) {
	for (name, mix) in [("create", false), ("mix", true)] {
		let mut group = criterion.benchmark_group(format!("hash_{name}"));
		for size in SIZES {
			let data: Vec<u8> = (0..size).map(|i| (i * 31 + 7) as u8).collect();
			let prev: Guid = [1, 2, 3, 4];
			group.throughput(Throughput::Bytes(size as u64));
			for (candidate, f) in CANDIDATES {
				group.bench_with_input(BenchmarkId::new(candidate, label(size)), &data, |b, data| {
					b.iter(|| f(black_box(data), mix.then_some(black_box(&prev))));
				});
			}
		}
		group.finish();
	}
}

criterion_group!(benches, hash);
criterion_main!(benches);
