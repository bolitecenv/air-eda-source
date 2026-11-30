#[cfg(not(target_arch = "wasm32"))]
pub use rayon::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
pub fn threads() -> usize {
    rayon::current_num_threads()
}
#[cfg(target_arch = "wasm32")]
pub fn threads() -> usize {
    1
}
#[cfg(target_arch = "wasm32")]
pub trait ParallelSlice<T> {
    fn par_iter(&self) -> std::slice::Iter<'_, T>;
}
#[cfg(target_arch = "wasm32")]
impl<T> ParallelSlice<T> for [T] {
    fn par_iter(&self) -> std::slice::Iter<'_, T> {
        self.iter()
    }
}
