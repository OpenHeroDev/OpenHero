#!/usr/bin/env bash
# Downloads NVIDIA's DLSS SDK, which the Linux build of OpenHero needs for
# DLSS upscaling, and copies its DLSS library beside the built program.
#
# The SDK is cloned to ../SDKs/DLSS-310.5.3 beside this checkout, the path
# `.cargo/config.toml` gives `DLSS_SDK`. Version 310.5.3 is the one
# `dlss_wgpu` 4.0 is written against. The SDK's licence is in its
# LICENSE.txt; a release must ship the DLSS library together with the
# notice from section 9.5 of its programming guide.
#
# Usage: scripts/fetch-dlss-sdk.sh
set -euo pipefail

cd "$(dirname "$0")/.."

version=310.5.3
sdk="../SDKs/DLSS-$version"

if [ ! -d "$sdk/lib/Linux_x86_64" ]; then
    mkdir -p ../SDKs
    git clone --depth 1 -b "v$version" https://github.com/NVIDIA/DLSS.git "$sdk"
fi

# The DLSS library is found beside the program at run time.
for dir in target-box/release target/release; do
    if [ -d "$dir" ]; then
        cp -u "$sdk/lib/Linux_x86_64/rel/libnvidia-ngx-dlss.so.$version" "$dir/"
    fi
done
echo "DLSS SDK $version is at $sdk"
