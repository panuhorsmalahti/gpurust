# Sourced by the test scripts: sets BACKEND to the backend library, as a path rustc accepts.
case "$(uname -s)" in
    Linux) BACKEND=$PWD/target/debug/librustc_codegen_gpu.so ;;
    *) BACKEND=$(cygpath -m "$PWD/target/debug/rustc_codegen_gpu.dll") ;;
esac
export BACKEND
