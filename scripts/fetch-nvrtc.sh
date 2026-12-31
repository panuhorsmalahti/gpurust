#!/usr/bin/env bash
# Downloads NVIDIA's runtime kernel compiler (NVRTC 12.9) into .toolchain/ (100 to 300 MB).
# It is covered by the CUDA Toolkit license, included in the archive.
set -euo pipefail
dest=${1:-$(dirname "$0")/../.toolchain/nvrtc}
case "$(uname -s)" in
    Linux) os=linux-x86_64 ext=tar.xz lib=lib/libnvrtc.so.12
        sha=82913658363892dbc0f2638b070476234476e06e084fed60db861cb7e161a6af ;;
    *) os=windows-x86_64 ext=zip lib=bin/nvrtc64_120_0.dll
        sha=1aa0644fa53c8ca34cdc73db17bcc73530557bdd3f582c7bfdbd7916c8b48f65 ;;
esac
name=cuda_nvrtc-$os-12.9.86-archive
if [ -e "$dest/$name/$lib" ]; then echo "NVRTC is already installed in $dest"; exit 0; fi
mkdir -p "$dest"
file="$dest/$name.$ext"
trap 'rm -f "$file"' EXIT
curl -fSL --retry 3 -o "$file" "https://developer.download.nvidia.com/compute/cuda/redist/cuda_nvrtc/$os/$name.$ext"
echo "$sha  $file" | sha256sum -c -
if [ $ext = zip ]; then unzip -q "$file" -d "$dest"; else tar -xJf "$file" -C "$dest"; fi
[ -e "$dest/$name/$lib" ] || { echo "$lib is missing from the archive"; exit 1; }
echo "Installed NVRTC in $dest"
