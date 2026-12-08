#!/usr/bin/env bash
set -euo pipefail

# Install toolchains and build gem + all cross-parser benchmark harnesses on Ubuntu 24.04 GCE VM.
# Expects the gem repository at REPO_DIR (default: /mnt/bench/gem).

REPO_DIR="${REPO_DIR:-/mnt/bench/gem}"
WORK_DIR="${WORK_DIR:-/mnt/bench/work}"
HARNESS_DIR="${REPO_DIR}/benchmarks/cross_parser/harnesses"
mkdir -p "${WORK_DIR}"

echo "==> [1/6] Installing system packages (OpenJDK 21, Maven, Go, build tools)..."
sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq \
  build-essential pkg-config git curl jq time pbzip2 zstd \
  openjdk-21-jdk-headless maven golang-go \
  python3 python3-dev python3-venv

export JAVA_HOME="/usr/lib/jvm/java-21-openjdk-amd64"
export PATH="${HOME}/.local/bin:${HOME}/.cargo/bin:${JAVA_HOME}/bin:${PATH}"

if ! command -v rustc >/dev/null 2>&1; then
  echo "==> [2/6] Installing Rust (stable)..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
  source "${HOME}/.cargo/env"
fi

if ! command -v uv >/dev/null 2>&1; then
  echo "==> [2/6] Installing uv..."
  curl -LsSf https://astral.sh/uv/install.sh | sh
fi

export PATH="${HOME}/.local/bin:${HOME}/.cargo/bin:${JAVA_HOME}/bin:${PATH}"

echo "==> Tool versions:"
python3 --version
uv --version
rustc --version
cargo --version
go version
java -version 2>&1 | awk 'NR<=2'
mvn -version | awk 'NR<=2'

# Read pinned upstream commits from upstream-refs.lock.json
MANTA_COMMIT=$(jq -r '.references[] | select(.repository=="dotabuff/manta") | .commit' "${REPO_DIR}/upstream-refs.lock.json")
ODOTA_COMMIT=$(jq -r '.references[] | select(.repository=="odota/parser") | .commit' "${REPO_DIR}/upstream-refs.lock.json")
echo "==> Pinned upstream commits: manta=${MANTA_COMMIT}, odota/parser=${ODOTA_COMMIT}"

echo "==> [3/6] Building gem release wheel into isolated benchmark venv..."
cd "${REPO_DIR}"
uv python install 3.12
uv venv --python 3.12 --clear "${WORK_DIR}/venv"
uv pip install --python "${WORK_DIR}/venv/bin/python" maturin pyarrow pandas numpy psutil protobuf python-snappy
(
  cd "${REPO_DIR}"
  source "${WORK_DIR}/venv/bin/activate"
  rm -rf "${WORK_DIR}/wheels"
  maturin build --release --locked --out "${WORK_DIR}/wheels"
  uv pip install --python "${WORK_DIR}/venv/bin/python" --force-reinstall "${WORK_DIR}"/wheels/gem_dota-*.whl
)
"${WORK_DIR}/venv/bin/python" -c "import gem; print('gem installed:', gem.__version__, gem.__file__)"

echo "==> [4/6] Building Rust harnesses (gem-core-bench & source2-demo-bench)..."
(
  cd "${HARNESS_DIR}/gem_core"
  cargo build --release
  cp target/release/gem-core-bench "${WORK_DIR}/gem-core-bench"
)
(
  cd "${HARNESS_DIR}/source2_demo"
  cargo build --release
  cp target/release/source2-demo-bench "${WORK_DIR}/source2-demo-bench"
)

echo "==> [5/6] Building Go harness (manta @ ${MANTA_COMMIT})..."
(
  rm -rf "${WORK_DIR}/manta-build"
  cp -r "${HARNESS_DIR}/manta" "${WORK_DIR}/manta-build"
  cd "${WORK_DIR}/manta-build"
  export GOTOOLCHAIN=go1.26.11
  go get "github.com/dotabuff/manta@${MANTA_COMMIT}"
  go mod tidy
  go build -o "${WORK_DIR}/manta-bench" .
)

echo "==> [6/6] Building Java harnesses (clarity 5.0.1 & odota/parser @ ${ODOTA_COMMIT})..."
(
  cd "${HARNESS_DIR}/clarity"
  mvn -B -q clean package
  cp target/clarity-bench.jar "${WORK_DIR}/clarity-bench.jar"
)
(
  if [ ! -d "${WORK_DIR}/odota-parser" ]; then
    git clone --quiet https://github.com/odota/parser.git "${WORK_DIR}/odota-parser"
  fi
  cd "${WORK_DIR}/odota-parser"
  git fetch --quiet origin
  git checkout --quiet "${ODOTA_COMMIT}"
  mvn -B -q clean package -DskipTests
  cp target/stats-0.1.0.jar "${WORK_DIR}/odota-parser.jar"
  mkdir -p "${WORK_DIR}/odota-cli-classes"
  javac -cp "${WORK_DIR}/odota-parser.jar" -d "${WORK_DIR}/odota-cli-classes" "${HARNESS_DIR}/odota_parser/OdotaCli.java"
)

SOURCE2_DEMO_VER=$(grep -A 2 'name = "source2-demo"' "${HARNESS_DIR}/source2_demo/Cargo.lock" | grep '^version =' | head -n 1 | cut -d'"' -f2 || echo "unknown")
GEM_COMMIT=$(git -C "${REPO_DIR}" rev-parse HEAD)

cat > "${WORK_DIR}/build_manifest.json" <<EOF
{
  "gem_commit": "${GEM_COMMIT}",
  "manta_commit": "${MANTA_COMMIT}",
  "odota_parser_commit": "${ODOTA_COMMIT}",
  "clarity_version": "5.0.1",
  "source2_demo_version": "${SOURCE2_DEMO_VER}",
  "python_version": "$("${WORK_DIR}/venv/bin/python" --version 2>&1)",
  "rustc_version": "$(rustc --version)",
  "go_version": "$(GOTOOLCHAIN=go1.26.11 go version)",
  "java_version": "$(java -version 2>&1 | awk 'NR==1' | tr -d '"')"
}
EOF

echo "==> Setup complete! Build manifest:"
cat "${WORK_DIR}/build_manifest.json"
