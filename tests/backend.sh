# Sourced by the test scripts: sets BACKEND to the backend library, as a path rustc accepts, and
# PANIC to the flags needed where unwinding is not supported yet.
case "$(uname -s)" in
    Linux) BACKEND=$PWD/target/debug/librustc_codegen_gpu.so PANIC= ;;
    *) BACKEND=$(cygpath -m "$PWD/target/debug/rustc_codegen_gpu.dll") PANIC=-Cpanic=abort ;;
esac
export BACKEND PANIC
