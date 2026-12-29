//! Groups faces into people: constrained average-linkage clustering over each face's nearest neighbours. Same rules and
//! thresholds as the phone app (tools/face-eval has the measurements behind them):
//!  1. every face being grouped gets its K nearest faces;
//!  2. the two groups with the highest average similarity merge while that is >= LINK;
//!  3. a face still alone joins the best-matching person if that match is good (ATTACH) and clearly the best (MARGIN).
//! Never: two faces of one photo together, two named people merged, a pair the user called different merged, a face
//! back into a person the user removed it from. Named and corrected people only grow; all others are regrouped on
//! every run and then take back the old id they overlap most.
use crate::facedb::{Store, DIM};
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

pub const LINK: f32 = 0.42;
pub const ATTACH: f32 = 0.33;
pub const MARGIN: f32 = 0.06;
pub const K: usize = 24;
/// Pairs of people at least this alike (but below LINK) are asked about: "Same person?"
pub const ASK: f32 = 0.36;

pub struct Rules { pub named: HashSet<i64>, pub kept: HashSet<i64>, pub not_same: HashSet<(i64, i64)>, pub rejected: HashMap<i64, HashSet<i64>> }
pub struct Grouping { pub changed: Vec<(i64, i64)>, /** person -> (faces, cover face id) */ pub people: BTreeMap<i64, (i64, i64)>, pub next_id: i64 }

// ---- similarity ----------------------------------------------------------------------------------------------------------

#[inline] fn dot_i8_plain(a: &[i8], b: &[i8]) -> i32 { a.iter().zip(b).map(|(x, y)| *x as i32 * *y as i32).sum() }
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_i8_avx2(a: &[i8], b: &[i8]) -> i32 {
    use std::arch::x86_64::*;
    unsafe {
        let mut s = _mm256_setzero_si256();
        for i in (0..DIM).step_by(16) {
            let x = _mm256_cvtepi8_epi16(_mm_loadu_si128(a.as_ptr().add(i) as _));
            let y = _mm256_cvtepi8_epi16(_mm_loadu_si128(b.as_ptr().add(i) as _));
            s = _mm256_add_epi32(s, _mm256_madd_epi16(x, y));
        }
        let h = _mm_add_epi32(_mm256_castsi256_si128(s), _mm256_extracti128_si256(s, 1));
        let h = _mm_add_epi32(h, _mm_shuffle_epi32(h, 0x4E));
        _mm_cvtsi128_si32(_mm_add_epi32(h, _mm_shuffle_epi32(h, 0xB1)))
    }
}
pub fn dot_i8(a: &[i8], b: &[i8]) -> i32 {
    assert!(a.len() == DIM && b.len() == DIM);
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") { return unsafe { dot_i8_avx2(a, b) } }
    dot_i8_plain(a, b)
}
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (x, y) = (a.chunks_exact(8), b.chunks_exact(8));
    let mut s = [0f32; 8];
    for (p, q) in x.zip(y) { for i in 0..8 { s[i] += p[i] * q[i] } }
    s.iter().sum()
}

/// For each row of `queries` its K most similar rows of `base` (itself left out), best first. Exact.
fn neighbours(s: &Store, queries: &[u32], base: &[u32], cancel: &AtomicBool, progress: &(dyn Fn(usize) + Sync)) -> Vec<Vec<(f32, u32)>> {
    const BLOCK: usize = 32;
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Vec<(f32, u32)>>> = Mutex::new(vec![vec![]; queries.len()]);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
    std::thread::scope(|sc| for _ in 0..threads {
        sc.spawn(|| loop {
            let from = next.fetch_add(BLOCK, Relaxed);
            if from >= queries.len() || cancel.load(Relaxed) { break }
            let qs = &queries[from..(from + BLOCK).min(queries.len())];
            let mut best: Vec<Vec<(f32, u32)>> = qs.iter().map(|_| Vec::with_capacity(K + 1)).collect();
            for bs in base.chunks(256) {                                  // small blocks: both sides stay in the CPU's cache
                for (q, top) in qs.iter().zip(&mut best) {
                    let (row, scale) = (s.row(*q as usize), s.scale[*q as usize]);
                    for b in bs {
                        if b == q { continue }
                        let sim = dot_i8(row, s.row(*b as usize)) as f32 * scale * s.scale[*b as usize];
                        if top.len() == K && sim <= top[K - 1].0 { continue }
                        let at = top.partition_point(|x| x.0 >= sim);
                        top.insert(at, (sim, *b)); top.truncate(K);
                    }
                }
            }
            let mut o = crate::base::lock(&out);
            for (i, t) in best.into_iter().enumerate() { o[from + i] = t }
            drop(o);
            progress(from + qs.len());
        });
    });
    out.into_inner().unwrap()
}

// ---- grouping --------------------------------------------------------------------------------------------------------------

struct Pair { s: f32, a: u32, b: u32, va: u32, vb: u32 }
impl PartialEq for Pair { fn eq(&self, o: &Self) -> bool { self.cmp(o).is_eq() } }
impl Eq for Pair {}
impl PartialOrd for Pair { fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(o)) } }
impl Ord for Pair { fn cmp(&self, o: &Self) -> std::cmp::Ordering { self.s.total_cmp(&o.s).then_with(|| (o.a, o.b).cmp(&(self.a, self.b))) } }

/// Groups of faces. A group of one is only its row in the store; bigger ones keep a running sum and their photos.
struct Groups<'a> {
    s: &'a Store, r: &'a Rules, parent: Vec<u32>, size: Vec<u32>, pid: Vec<i64>, version: Vec<u32>,
    big: HashMap<u32, (Vec<f32>, HashSet<u32>)>, rejects: HashMap<u32, HashSet<i64>>,
}
impl Groups<'_> {
    fn find(&mut self, x: u32) -> u32 {
        let mut r = x;
        while self.parent[r as usize] != r { r = self.parent[r as usize] }
        let mut c = x;
        while self.parent[c as usize] != r { let n = self.parent[c as usize]; self.parent[c as usize] = r; c = n }
        r
    }
    fn sum(&self, g: u32) -> std::borrow::Cow<'_, [f32]> { match self.big.get(&g) { Some(b) => (&b.0[..]).into(), None => self.s.vec(g as usize).into() } }
    fn linkage(&self, a: u32, b: u32) -> f32 { dot(&self.sum(a), &self.sum(b)) / (self.size[a as usize] as f32 * self.size[b as usize] as f32) }
    fn has_file(&self, g: u32, f: u32) -> bool { match self.big.get(&g) { Some(b) => b.1.contains(&f), None => self.s.file[g as usize] == f } }
    fn share_photo(&self, a: u32, b: u32) -> bool {
        match (self.big.get(&a), self.big.get(&b)) {
            (Some(x), Some(y)) => { let (s, l) = if x.1.len() <= y.1.len() { (&x.1, &y.1) } else { (&y.1, &x.1) }; s.iter().any(|f| l.contains(f)) }
            (None, _) => self.has_file(b, self.s.file[a as usize]),
            _ => self.has_file(a, self.s.file[b as usize]),
        }
    }
    fn allowed(&self, a: u32, b: u32) -> bool {
        let (pa, pb) = (self.pid[a as usize], self.pid[b as usize]);
        if pa > 0 && pb > 0 && (self.r.named.contains(&pa) && self.r.named.contains(&pb) || self.r.not_same.contains(&(pa.min(pb), pa.max(pb)))) { return false }
        if pb > 0 && self.rejects.get(&a).is_some_and(|r| r.contains(&pb)) || pa > 0 && self.rejects.get(&b).is_some_and(|r| r.contains(&pa)) { return false }
        !self.share_photo(a, b)
    }
    fn grow(&mut self, g: u32) { if !self.big.contains_key(&g) { self.big.insert(g, (self.s.vec(g as usize), HashSet::from([self.s.file[g as usize]]))); } }
    fn merge(&mut self, x: u32, y: u32) {
        let (a, b) = if self.size[x as usize] >= self.size[y as usize] { (x, y) } else { (y, x) };
        self.grow(a);
        self.parent[b as usize] = a;
        let other = self.big.remove(&b);
        let g = self.big.get_mut(&a).unwrap();
        match other {
            Some((sum, files)) => { for (p, q) in g.0.iter_mut().zip(&sum) { *p += q } g.1.extend(files) }
            None => { self.s.add_to(b as usize, &mut g.0); g.1.insert(self.s.file[b as usize]); }
        }
        self.size[a as usize] += self.size[b as usize];
        if let Some(rb) = self.rejects.remove(&b) { self.rejects.entry(a).or_default().extend(rb) }
        let (pa, pb) = (self.pid[a as usize], self.pid[b as usize]);
        self.pid[a as usize] = if pa > 0 && pb > 0 { if self.r.named.contains(&pb) && !self.r.named.contains(&pa) { pb } else { pa } } else if pa > 0 { pa } else { pb };
        self.pid[b as usize] = 0;
        self.version[a as usize] += 1;
    }
}

/// `progress` gets 0..=1000. None when cancelled.
pub fn group(s: &Store, rules: &Rules, first_new: i64, cancel: &AtomicBool, progress: &(dyn Fn(usize) + Sync)) -> Option<Grouping> {
    let n = s.len();
    let mut g = Groups { s, r: rules, parent: (0..n as u32).collect(), size: vec![0; n], pid: vec![0; n], version: vec![0; n], big: HashMap::new(), rejects: HashMap::new() };
    let (mut base, mut queries) = (vec![], vec![]);
    let mut previous = vec![0i64; n];
    let mut root_of: HashMap<i64, u32> = HashMap::new();
    for r in 0..n as u32 {
        let p = s.person[r as usize];
        if p < 0 { continue }                                              // dismissed
        base.push(r);
        g.size[r as usize] = 1;
        if p == 0 || !rules.kept.contains(&p) { previous[r as usize] = p; queries.push(r); continue }
        match root_of.get(&p) {
            None => { root_of.insert(p, r); g.pid[r as usize] = p; g.grow(r); }
            Some(&root) => {
                g.parent[r as usize] = root; g.size[root as usize] += 1;
                let b = g.big.get_mut(&root).unwrap();
                s.add_to(r as usize, &mut b.0); b.1.insert(s.file[r as usize]);
            }
        }
    }
    if !rules.rejected.is_empty() {
        for r in 0..n as u32 { if s.person[r as usize] >= 0 && let Some(set) = rules.rejected.get(&s.ids[r as usize]) { let root = g.find(r); g.rejects.entry(root).or_default().extend(set) } }
    }

    let near = neighbours(s, &queries, &base, cancel, &|d| progress(900 * d / queries.len().max(1)));
    if cancel.load(Relaxed) { return None }

    let mut heap = BinaryHeap::new();
    for (q, list) in queries.iter().zip(&near) {
        for &(sim, r) in list { if sim < LINK { break } if s.file[r as usize] != s.file[*q as usize] { heap.push(Pair { s: sim, a: *q, b: r, va: 0, vb: 0 }) } }
    }
    let (total, mut popped) = (heap.len().max(1), 0);
    while let Some(p) = heap.pop() {
        popped += 1;
        if popped % 4096 == 0 { progress(900 + 80 * popped.min(total) / total) }
        let (a, b) = (g.find(p.a), g.find(p.b));
        if a == b { continue }
        if a != p.a || b != p.b || g.version[a as usize] != p.va || g.version[b as usize] != p.vb {
            let fresh = g.linkage(a, b);                                      // average linkage never rises: safe to re-score late
            if fresh >= LINK { heap.push(Pair { s: fresh, a, b, va: g.version[a as usize], vb: g.version[b as usize] }) }
            continue;
        }
        if g.allowed(a, b) { g.merge(a, b) }
    }
    drop(heap);

    // faces still alone: decided against the groups as they are now, then applied
    let mut attach = vec![];
    for (q, list) in queries.iter().zip(&near) {
        let me = g.find(*q);
        if g.size[me as usize] != 1 { continue }
        let mut cands: Vec<(u32, f32)> = vec![];
        let e = g.sum(me).into_owned();
        for &(_, r) in list {
            let c = g.find(r);
            if g.size[c as usize] < 2 || cands.iter().any(|x| x.0 == c) { continue }
            cands.push((c, dot(&e, &g.sum(c)) / g.size[c as usize] as f32));
        }
        let (mut best, mut best_sim, mut second) = (None, -2f32, -2f32);
        for (c, sim) in cands {
            let ok = !g.has_file(c, s.file[*q as usize]) && !(g.pid[c as usize] > 0 && g.rejects.get(&me).is_some_and(|r| r.contains(&g.pid[c as usize])));
            if ok && sim > best_sim { if best.is_some() { second = second.max(best_sim) } best = Some(c); best_sim = sim } else { second = second.max(sim) }
        }
        if let Some(c) = best && best_sim >= ATTACH && best_sim - second >= MARGIN { attach.push((*q, c)) }
    }
    for (q, c) in attach {
        let (root, me) = (g.find(c), g.find(q));
        if root != me && !g.has_file(root, s.file[q as usize]) { g.merge(root, me) }
    }
    progress(990);

    // a regrouped person takes back the old id it shares most faces with, so "Person 12" stays Person 12
    let mut overlap: HashMap<(u32, i64), usize> = HashMap::new();
    for r in 0..n as u32 {
        if previous[r as usize] <= 0 { continue }
        let root = g.find(r);
        if g.pid[root as usize] > 0 || g.size[root as usize] < 2 { continue }
        *overlap.entry((root, previous[r as usize])).or_default() += 1;
    }
    let mut order: Vec<_> = overlap.into_iter().map(|((root, p), c)| (std::cmp::Reverse(c), p, root)).collect();
    order.sort();
    let (mut reuse, mut used) = (HashMap::new(), HashSet::new());
    for (_, p, root) in order { if !reuse.contains_key(&root) && used.insert(p) { reuse.insert(root, p); } }

    let mut next_id = first_new;
    let mut changed = vec![];
    let mut members: BTreeMap<i64, Vec<u32>> = BTreeMap::new();
    for r in 0..n as u32 {
        let old = s.person[r as usize];
        if old < 0 { continue }
        let root = g.find(r);
        if g.pid[root as usize] == 0 && g.size[root as usize] >= 2 { g.pid[root as usize] = reuse.get(&root).copied().unwrap_or_else(|| { next_id += 1; next_id - 1 }) }
        let p = g.pid[root as usize];
        if p != old { changed.push((s.ids[r as usize], p)) }
        if p > 0 { members.entry(p).or_default().push(r) }
    }
    // cover: a clear, typical face (high quality, close to the person's average look)
    let mut people = BTreeMap::new();
    for (p, rows) in members {
        let root = g.find(rows[0]);
        let c = g.sum(root);
        let norm = dot(&c, &c).sqrt().max(1e-6);
        let score = |r: u32| s.quality[r as usize] + 0.5 * dot(&s.vec(r as usize), &c) / norm;
        let mut best = (rows[0], f32::MIN);
        for &r in &rows { let v = score(r); if v > best.1 { best = (r, v) } }
        people.insert(p, (rows.len() as i64, s.ids[best.0 as usize]));
    }
    Some(Grouping { changed, people, next_id })
}

/// Average vectors and photos of the given people.
fn averages(s: &Store, want: &dyn Fn(i64) -> bool) -> BTreeMap<i64, (Vec<f32>, HashSet<u32>)> {
    let mut m: BTreeMap<i64, (Vec<f32>, HashSet<u32>, f32)> = BTreeMap::new();
    for r in 0..s.len() {
        if !want(s.person[r]) { continue }
        let e = m.entry(s.person[r]).or_insert_with(|| (vec![0.0; DIM], HashSet::new(), 0.0));
        s.add_to(r, &mut e.0); e.1.insert(s.file[r]); e.2 += 1.0;
    }
    m.into_iter().map(|(p, (mut v, f, n))| { v.iter_mut().for_each(|x| *x /= n); (p, (v, f)) }).collect()
}

/// Pairs of people that match well on average but weren't merged by themselves, most alike first.
pub fn suggest_merges(s: &Store, visible: &HashSet<i64>, named: &HashSet<i64>, not_same: &HashSet<(i64, i64)>) -> Vec<(i64, i64, f32)> {
    let m: Vec<_> = averages(s, &|p| visible.contains(&p)).into_iter().collect();
    let mut out = vec![];
    for (i, (a, x)) in m.iter().enumerate() {
        for (b, y) in &m[i + 1..] {
            let sim = dot(&x.0, &y.0);
            if sim < ASK || named.contains(a) && named.contains(b) || not_same.contains(&(*a, *b)) || x.1.iter().any(|f| y.1.contains(f)) { continue }
            out.push((*a, *b, sim));
        }
    }
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out
}

/// The people a face most likely belongs to: (person, average similarity), best first.
pub fn likely_people(s: &Store, face: &[f32], visible: &HashSet<i64>, min: f32) -> Vec<(i64, f32)> {
    let mut v: Vec<_> = averages(s, &|p| visible.contains(&p)).into_iter().map(|(p, (m, _))| (p, dot(face, &m))).filter(|x| x.1 >= min).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v
}

/// Best face per photo at least `min` alike, strongest first.
pub fn search(s: &Store, face: &[f32], min: f32, max: usize) -> Vec<(String, f32)> {
    let (q, scale) = crate::facedb::quantize(face);
    let mut best: HashMap<u32, f32> = HashMap::new();
    for r in 0..s.len() {
        let sim = dot_i8(&q, s.row(r)) as f32 * scale * s.scale[r];
        if sim >= min { let e = best.entry(s.file[r]).or_insert(sim); *e = e.max(sim) }
    }
    let mut v: Vec<_> = best.into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(max);
    v.into_iter().map(|(f, sim)| (s.paths[f as usize].clone(), sim)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rng(seed: &mut u64) -> f32 { *seed ^= *seed << 13; *seed ^= *seed >> 7; *seed ^= *seed << 17; (*seed % 20001) as f32 / 10000.0 - 1.0 }
    /// `people` centres with `per` noisy faces each, every face in its own photo.
    fn store(people: usize, per: usize, noise: f32) -> Store {
        let mut seed = 42u64; let mut s = Store::default();
        for _ in 0..people {
            let c: Vec<f32> = (0..DIM).map(|_| rng(&mut seed)).collect();
            for _ in 0..per {
                let mut v: Vec<f32> = c.iter().map(|x| x + noise * rng(&mut seed)).collect();
                let n = dot(&v, &v).sqrt(); v.iter_mut().for_each(|x| *x /= n);
                let (q, sc) = crate::facedb::quantize(&v);
                let r = s.ids.len(); s.ids.push(r as i64 + 1); s.file.push(r as u32); s.paths.push(format!("p{r}")); s.person.push(0); s.quality.push(0.5); s.scale.push(sc); s.q.extend(q);
            }
        }
        s
    }
    fn rules() -> Rules { Rules { named: HashSet::new(), kept: HashSet::new(), not_same: HashSet::new(), rejected: HashMap::new() } }
    fn run(s: &Store, r: &Rules) -> Grouping { group(s, r, 100, &AtomicBool::new(false), &|_| ()).unwrap() }
    fn put(s: &mut Store, g: &Grouping) { for (f, p) in &g.changed { s.person[*f as usize - 1] = *p } }

    #[test] fn groups_and_keeps_ids() {
        let mut s = store(6, 8, 0.8);
        let g = run(&s, &rules());
        assert_eq!(g.people.len(), 6); assert!(g.people.values().all(|p| p.0 == 8));
        put(&mut s, &g);
        assert!(run(&s, &rules()).changed.is_empty());                        // a second run changes nothing, ids included
    }
    #[test] fn constraints() {
        let mut s = store(1, 6, 0.5);
        s.file[1] = 0;                                                        // two faces in one photo
        let g = run(&s, &rules()); put(&mut s, &g);
        assert_ne!(s.person[0], s.person[1]);
        let mut s = store(1, 6, 0.5);
        for i in 0..3 { s.person[i] = 7 } for i in 3..6 { s.person[i] = 8 }
        let mut r = rules(); r.kept = [7, 8].into();
        assert_eq!(run(&s, &r).people.len(), 2);                              // both curated: existing people aren't compared
        s.person[5] = 0; r.rejected.insert(6, [8, 7].into());
        let g = run(&s, &r); put(&mut s, &g);
        assert_eq!(s.person[5], 0);                                           // rejected from both
    }
    #[test] fn i8_dot_matches() {
        let a: Vec<i8> = (0..DIM).map(|i| (i * 7 % 255) as u8 as i8).collect(); let b: Vec<i8> = (0..DIM).map(|i| (i * 13 % 251) as u8 as i8).collect();
        assert_eq!(dot_i8(&a, &b), dot_i8_plain(&a, &b));
    }
}
