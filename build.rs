fn main() {
    println!("cargo:rerun-if-changed=kernels");
    cc::Build::new().cpp(true).std("c++17").opt_level(2).file("kernels/cpu_ref.cpp").file("kernels/lexer_cpu.cpp").compile("cpu_ref");
}
