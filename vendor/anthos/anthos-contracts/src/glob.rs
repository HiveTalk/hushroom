//! Pure-Rust path glob helpers (`**`, `*`, `?`) for project scope resolution (`glob.rs`).

pub fn normalize_rel_path(path: &str) -> String {
    let norm = path.replace('\\', "/");
    norm.trim()
        .trim_start_matches("./")
        .trim_start_matches('/')
        .trim_start_matches("anthos/")
        .to_string()
}

pub fn glob_specificity(glob: &str) -> usize {
    glob.chars().filter(|&c| c != '*' && c != '?').count()
}

/// Pure-Rust path glob matcher supporting `**`, `*`, and `?` over `/`-normalized paths.
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let pat = pattern.replace('\\', "/");
    let p = pat.trim_start_matches("./").trim_start_matches('/').as_bytes();
    glob_bytes(p, text.as_bytes())
}

fn glob_bytes(p: &[u8], t: &[u8]) -> bool {
    if p.is_empty() {
        return t.is_empty();
    }
    if p.starts_with(b"**") {
        let rest = if p.get(2) == Some(&b'/') {
            &p[3..]
        } else {
            &p[2..]
        };
        if glob_bytes(rest, t) {
            return true;
        }
        for i in 0..t.len() {
            if glob_bytes(p, &t[i + 1..]) {
                return true;
            }
        }
        return false;
    }
    match p[0] {
        b'*' => {
            if glob_bytes(&p[1..], t) {
                return true;
            }
            if let Some(&first) = t.first()
                && first != b'/'
            {
                return glob_bytes(p, &t[1..]);
            }
            false
        }
        b'?' => {
            if let Some(&first) = t.first()
                && first != b'/'
            {
                glob_bytes(&p[1..], &t[1..])
            } else {
                false
            }
        }
        ch => {
            if t.first() == Some(&ch) {
                glob_bytes(&p[1..], &t[1..])
            } else {
                false
            }
        }
    }
}
