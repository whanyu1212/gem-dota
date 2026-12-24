#!/usr/bin/env bash
# Runs only on the disposable Ubuntu worker. All paths are relative to its
# private job directory. Reference: benchmarks/cross_parser/setup_vm.sh.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
export DEBIAN_FRONTEND=noninteractive

timeout 180 sudo apt-get -qq update
timeout 240 sudo DEBIAN_FRONTEND=noninteractive apt-get install -qq -y build-essential pkg-config curl bzip2 zstd
timeout 160 bash -o pipefail -c 'curl --retry 3 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal'
timeout 90 bash -o pipefail -c 'curl --retry 3 -LsSf https://astral.sh/uv/install.sh | sh'
rustc --version
uv --version

for revision in baseline candidate; do
    mkdir "$revision"
    tar xzf "$revision.tar.gz" -C "$revision"
    (
        cd "$revision"
        timeout 240 uv sync --python 3.10 --locked --no-install-project
        source .venv/bin/activate
        timeout 90 uv pip install 'maturin>=1.16,<2.0'
        timeout 480 maturin build --release --locked -o wheels
        timeout 90 uv pip install --no-deps wheels/gem_dota-*.whl
        python -c 'import gem, pyarrow, sys; print(gem.__file__, pyarrow.__version__, sys.version)'
    )
done

timeout 2200 python3 -m scripts._state_worker
