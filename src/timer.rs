//! Measurements for `GPURUST_STATS`.

/// Reports how long something took, if `GPURUST_STATS` is set.
pub struct Timer(&'static str, std::time::Instant);
impl Timer {
    pub fn new(what: &'static str) -> Self {
        Timer(what, std::time::Instant::now())
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if std::env::var_os("GPURUST_STATS").is_some() {
            eprintln!("[gpurust] {}: {:.2} ms", self.0, self.1.elapsed().as_secs_f64() * 1e3);
        }
    }
}
