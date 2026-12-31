#!/usr/bin/env bash
# Downloads NVIDIA's runtime kernel compiler (NVRTC 12.9) into .toolchain/. About 300 MB.
# It is covered by the CUDA Toolkit license, included in the archive.
set -euo pipefail
dest=${1:-$(dirname "$0")/../.toolchain/nvrtc}
name=cuda_nvrtc-windows-x86_64-12.9.86-archive
sha=1aa0644fa53c8ca34cdc73db17bcc73530557bdd3f582c7bfdbd7916c8b48f65
if [ -e "$dest/$name/bin/nvrtc64_120_0.dll" ]; then echo "NVRTC is already installed in $dest"; exit 0; fi
mkdir -p "$dest"
zip="$dest/$name.zip"
trap 'rm -f "$zip"' EXIT
curl -fSL --retry 3 -o "$zip" "https://developer.download.nvidia.com/compute/cuda/redist/cuda_nvrtc/windows-x86_64/$name.zip"
echo "$sha  $zip" | sha256sum -c -
unzip -q "$zip" -d "$dest"
echo "Installed NVRTC in $dest"
