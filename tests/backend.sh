# Sourced by the test scripts: sets BACKEND to the backend library, as a path rustc accepts.
# GPURUST_BUILD names another directory in target/ than debug.
case "$(uname -s)" in
    Linux) BACKEND=$PWD/target/${GPURUST_BUILD:-debug}/librustc_codegen_gpu.so ;;
    *) BACKEND=$(cygpath -m "$PWD/target/${GPURUST_BUILD:-debug}/rustc_codegen_gpu.dll") ;;
esac
export BACKEND
