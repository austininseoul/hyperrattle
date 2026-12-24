//! 1:1 Native Rust twin mechanically transpiled from our pure Anthropic Rattle crates.
#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unreachable_patterns)]

pub mod shims {
    #[inline]
    pub fn fill_bytes(dst: &mut [u8], val: u8) {
        dst.fill(val);
    }

    #[inline]
    pub fn copy_run(buf: &mut [u8], src_start: usize, dst_start: usize, len: usize) {
        if len == 0 {
            return;
        }
        buf.copy_within(src_start..src_start + len, dst_start);
    }
}

pub mod time;
pub mod geom;
pub mod color;
pub mod keyframe;
pub mod surface;
pub mod vector;
pub mod compose;
pub mod audio;
pub mod project;
pub mod hf_timeline;
pub mod hf_layout;
pub mod hf_html_patch;

#[cfg(test)]
pub(crate) mod antt_vectors {
    /// Compares `eval` with each line of `verification/vectors.tsv` of one suite.
    /// Returns the names of the definitions that it compared.
    pub fn check(suite: &str, eval: impl Fn(&str, &[u64]) -> u64) -> Vec<String> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../verification/vectors.tsv");
        let text = std::fs::read_to_string(path).expect("vectors.tsv must be readable");
        let prefix = format!("{suite}.");
        let mut names: Vec<String> = Vec::new();
        for line in text.lines().filter(|l| l.starts_with(&prefix)) {
            let cells: Vec<&str> = line.split('\t').collect();
            let (name, arguments) = (cells[0], cells[1]);
            if names.last().map(String::as_str) != Some(name) {
                names.push(name.to_string());
            }
            if let Some(table) = arguments.strip_prefix("table ") {
                check_table(name, table, cells[2], cells[3], &eval);
                continue;
            }
            let values: Vec<u64> = arguments
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            let wanted: u64 = cells[2].parse().unwrap();
            assert_eq!(eval(name, &values), wanted, "{name} {values:?}");
        }
        names
    }

    fn check_table(
        name: &str,
        table: &str,
        count: &str,
        hash: &str,
        eval: &impl Fn(&str, &[u64]) -> u64,
    ) {
        let axes: Vec<(u64, u64)> = table
            .split_whitespace()
            .map(|axis| {
                let (limit, step) = axis.split_once('/').unwrap();
                (limit.parse().unwrap(), step.parse().unwrap())
            })
            .collect();
        let mut point = vec![0u64; axes.len()];
        let (mut n, mut h) = (0u64, 0xCBF2_9CE4_8422_2325u64);
        'points: loop {
            h = (h ^ eval(name, &point)).wrapping_mul(0x100_0000_01B3);
            n += 1;
            for i in (0..axes.len()).rev() {
                point[i] += axes[i].1;
                if point[i] <= axes[i].0 {
                    continue 'points;
                }
                point[i] = 0;
            }
            break;
        }
        assert_eq!(n, count.parse::<u64>().unwrap(), "{name} table size");
        assert_eq!(h, hash.parse::<u64>().unwrap(), "{name} table {table}");
    }
}
