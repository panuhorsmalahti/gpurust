// exit-code: must match the LLVM build, including the panic message on stderr.
use std::hint::black_box as bb;
fn main() {
    let v = vec![1, 2, 3];
    println!("before {}", v[bb(1)]);
    println!("{}", v[bb(7)]);
}
