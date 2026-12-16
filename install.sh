#!/usr/bin/env bash
# Install usage-left from GitHub Releases.
#
# Supports Linux (amd64, amd32, arm32, arm64; glibc & musl), macOS (amd64, arm64),
# and Windows Git Bash / MSYS2 / Cygwin (amd64, amd32, arm64).
# Bash 3.2+ compatible (macOS /bin/bash). Verifies SHA256SUMS.txt before extract,
# rejects symlinks / hardlinks / path traversal, and never edits shell profiles.
#
#   curl -fsSL https://raw.githubusercontent.com/vaelworks/usage-left/dev/install.sh | bash
#   USAGE_LEFT_VERSION=v0.0.0-alpha.1 USAGE_LEFT_INSTALL_DIR=~/.local bash install.sh

set -euo pipefail
set -f
export LC_ALL=C
umask 022

DEFAULT_RELEASE_BASE="https://github.com/vaelworks/usage-left/releases/download"
DEFAULT_LATEST_URL="https://raw.githubusercontent.com/vaelworks/usage-left/dev/latest.txt"

MAX_TAG_LEN=80
MAX_LATEST_BYTES=128
MAX_SUMS_BYTES=1048576
MAX_ARCHIVE_BYTES=104857600
MAX_ARCHIVE_ENTRIES=256

BIN_NAME="usage-left"
VERSION="${USAGE_LEFT_VERSION:-}"
BIN_DIR="${USAGE_LEFT_BIN_DIR:-}"
INSTALL_DIR="${USAGE_LEFT_INSTALL_DIR:-}"
LIBC="${USAGE_LEFT_LIBC:-}"
RELEASE_BASE="${USAGE_LEFT_RELEASE_BASE:-${DEFAULT_RELEASE_BASE}}"
LATEST_URL="${USAGE_LEFT_LATEST_URL:-${DEFAULT_LATEST_URL}}"
NO_MODIFY_PATH=0
SHOW_HELP=0

if [[ "${USAGE_LEFT_NO_MODIFY_PATH:-0}" = "1" || "${USAGE_LEFT_NO_MODIFY_PATH:-}" = "true" ]]; then
  NO_MODIFY_PATH=1
fi

TMP_DIR=""
CLEANED=0

die() {
  printf 'usage-left: error: %s\n' "$*" >&2
  exit 1
}

log() {
  printf 'usage-left: %s\n' "$*" >&2
}

usage() {
  cat <<'EOF'
Usage: install.sh [options]

Install usage-left from GitHub Releases into your bin directory.
Runs on Linux, macOS, and Windows Git Bash / MSYS2 / Cygwin (bash 3.2+).
Verifies SHA256SUMS.txt before extracting. Never modifies shell profiles.

Options:
  -v, --version <tag>       Release tag (e.g. v0.0.0-alpha.1 or 0.0.0-alpha.1).
                            Default: latest.txt
  --bin-dir <dir>           Direct bin directory (overrides --install-dir and XDG_BIN_HOME;
                            default: ~/AppData/Local/Programs/bin on Windows, ~/.local/bin on Unix)
  -d, --install-dir <dir>   Install prefix; binary goes into <dir>/bin
  --libc <glibc|musl>       Linux libc flavor (default: auto-detect)
  --release-base <url>      Override release download base URL
  --latest-url <url>        Override latest.txt URL
  --no-modify-path          Do not print a PATH export hint
  -h, --help                Show this help and exit

Environment overrides:
  USAGE_LEFT_VERSION          Same as --version
  USAGE_LEFT_BIN_DIR          Same as --bin-dir (direct bin directory)
  USAGE_LEFT_INSTALL_DIR      Same as --install-dir (prefix; installs to <dir>/bin)
  XDG_BIN_HOME                Fallback bin directory when --bin-dir/--install-dir are unset
  USAGE_LEFT_LIBC             Same as --libc (glibc or musl)
  USAGE_LEFT_RELEASE_BASE     Same as --release-base
  USAGE_LEFT_LATEST_URL       Same as --latest-url
  USAGE_LEFT_NO_MODIFY_PATH=1 Same as --no-modify-path

Examples:
  curl -fsSL https://raw.githubusercontent.com/vaelworks/usage-left/dev/install.sh | bash
  curl -fsSL https://raw.githubusercontent.com/vaelworks/usage-left/dev/install.sh | bash -s -- --version v0.0.0-alpha.1
EOF
}

cleanup() {
  if [[ "${CLEANED}" -eq 1 ]]; then
    return 0
  fi
  CLEANED=1
  if [[ -n "${TMP_DIR}" && -d "${TMP_DIR}" ]]; then
    rm -rf -- "${TMP_DIR}"
    TMP_DIR=""
  fi
}

on_signal() {
  cleanup
  exit 130
}

trap cleanup EXIT
trap on_signal INT TERM HUP

parse_args() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      -v|--version)
        [[ $# -ge 2 ]] || die "$1 requires a value"
        VERSION="$2"
        shift 2
        ;;
      --version=*)
        VERSION="${1#*=}"
        shift
        ;;
      --bin-dir)
        [[ $# -ge 2 ]] || die "$1 requires a value"
        BIN_DIR="$2"
        shift 2
        ;;
      --bin-dir=*)
        BIN_DIR="${1#*=}"
        shift
        ;;
      -d|--install-dir)
        [[ $# -ge 2 ]] || die "$1 requires a value"
        INSTALL_DIR="$2"
        shift 2
        ;;
      --install-dir=*)
        INSTALL_DIR="${1#*=}"
        shift
        ;;
      --libc)
        [[ $# -ge 2 ]] || die "$1 requires a value"
        LIBC="$2"
        shift 2
        ;;
      --libc=*)
        LIBC="${1#*=}"
        shift
        ;;
      --release-base)
        [[ $# -ge 2 ]] || die "$1 requires a value"
        RELEASE_BASE="$2"
        shift 2
        ;;
      --release-base=*)
        RELEASE_BASE="${1#*=}"
        shift
        ;;
      --latest-url)
        [[ $# -ge 2 ]] || die "$1 requires a value"
        LATEST_URL="$2"
        shift 2
        ;;
      --latest-url=*)
        LATEST_URL="${1#*=}"
        shift
        ;;
      --no-modify-path)
        NO_MODIFY_PATH=1
        shift
        ;;
      -h|--help)
        SHOW_HELP=1
        shift
        ;;
      --)
        shift
        if [[ $# -gt 0 ]]; then
          die "unexpected positional argument: $1"
        fi
        ;;
      *)
        die "unknown option: $1 (try --help)"
        ;;
    esac
  done
}

validate_url() {
  local url="$1"
  case "${url}" in
    https://*)
      return 0
      ;;
    http://127.0.0.1:*|http://127.0.0.1/*|http://localhost:*|http://localhost/*|file://*)
      return 0
      ;;
    *)
      die "refusing non-HTTPS URL: ${url}"
      ;;
  esac
}

download_file() {
  local url="$1"
  local dest="$2"
  local max_bytes="$3"

  validate_url "${url}"

  if command -v curl >/dev/null 2>&1; then
    # Bash 3.2 (macOS /bin/bash) + set -u crashes on "${empty_array[@]}";
    # branch cleanly instead of building a proto_flags array.
    if [[ "${url}" = https://* ]]; then
      curl -fsSL --proto '=https' --tlsv1.2 --max-filesize "${max_bytes}" --output "${dest}" "${url}" \
        || die "failed to download ${url}"
    else
      curl -fsSL --max-filesize "${max_bytes}" --output "${dest}" "${url}" \
        || die "failed to download ${url}"
    fi
  elif command -v wget >/dev/null 2>&1; then
    if [[ "${url}" = https://* ]]; then
      wget -q --https-only --secure-protocol=TLSv1_2 -O "${dest}" "${url}" \
        || die "failed to download ${url}"
    else
      wget -q -O "${dest}" "${url}" || die "failed to download ${url}"
    fi
  else
    die "either curl or wget is required"
  fi

  local actual_size
  actual_size=$(wc -c < "${dest}" | tr -d '[:space:]')
  if [[ -z "${actual_size}" || "${actual_size}" -gt "${max_bytes}" ]]; then
    die "downloaded file from ${url} exceeds size cap (${max_bytes} bytes)"
  fi
}

validate_tag() {
  local raw="$1"
  raw=$(printf '%s' "${raw}" | tr -d '\r\n' | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')
  if [[ -z "${raw}" ]]; then
    die "release version is empty"
  fi
  if [[ "${#raw}" -gt "${MAX_TAG_LEN}" ]]; then
    die "release version is too long"
  fi
  if [[ "${raw}" != v* ]]; then
    raw="v${raw}"
  fi
  if ! printf '%s' "${raw}" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$'; then
    die "invalid release version: ${raw}"
  fi
  printf '%s' "${raw}"
}

detect_libc() {
  if [[ -n "${LIBC}" ]]; then
    case "${LIBC}" in
      glibc|musl)
        printf '%s' "${LIBC}"
        return 0
        ;;
      *)
        die "unsupported USAGE_LEFT_LIBC '${LIBC}' (expected glibc or musl)"
        ;;
    esac
  fi

  if command -v ldd >/dev/null 2>&1; then
    if ldd --version 2>&1 | grep -qi 'musl'; then
      printf 'musl'
      return 0
    fi
  fi
  if [[ -f /etc/alpine-release ]]; then
    printf 'musl'
    return 0
  fi
  printf 'glibc'
}

detect_platform() {
  local uname_s uname_m os arch libc_suffix ext bin_suffix
  uname_s=$(uname -s)
  uname_m=$(uname -m)

  case "${uname_s}" in
    Linux)
      os="linux"
      ext="tar.gz"
      bin_suffix=""
      ;;
    Darwin)
      os="macos"
      ext="tar.gz"
      bin_suffix=""
      ;;
    MINGW*|MSYS*|CYGWIN*)
      os="windows"
      ext="zip"
      bin_suffix=".exe"
      ;;
    *)
      die "unsupported operating system: ${uname_s}"
      ;;
  esac

  case "${uname_m}" in
    x86_64|amd64|AMD64)
      arch="amd64"
      ;;
    i686|i386|x86)
      arch="amd32"
      ;;
    armv7l|armv7*|armhf)
      arch="arm32"
      ;;
    aarch64|arm64|ARM64)
      arch="arm64"
      ;;
    *)
      die "unsupported architecture: ${uname_m}"
      ;;
  esac

  if [[ "${os}" = "linux" ]]; then
    libc_suffix="-$(detect_libc)"
    if [[ "${libc_suffix}" = "-musl" && "${arch}" != "amd64" && "${arch}" != "arm64" ]]; then
      die "musl artifacts are published for linux amd64/arm64; use --libc glibc on ${arch}"
    fi
  else
    libc_suffix=""
  fi

  printf '%s|%s|%s|%s|%s' "${os}" "${arch}" "${libc_suffix}" "${ext}" "${bin_suffix}"
}

sha256_file() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -- "${file}" | awk '{print tolower($1)}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 -- "${file}" | awk '{print tolower($1)}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "${file}" | awk '{print tolower($NF)}'
  else
    die "no SHA-256 tool found (need sha256sum, shasum, or openssl)"
  fi
}

verify_checksum() {
  local sums_file="$1"
  local archive_file="$2"
  local asset_name="$3"
  local expected actual

  expected=$(awk -v name="${asset_name}" '
    {
      fname = $2
      sub(/^\*/, "", fname)
      if (fname == name) {
        print tolower($1)
        exit 0
      }
    }
  ' "${sums_file}")

  if [[ -z "${expected}" ]]; then
    die "checksum for ${asset_name} not found in SHA256SUMS.txt"
  fi
  if ! printf '%s' "${expected}" | grep -Eq '^[0-9a-f]{64}$'; then
    die "malformed SHA-256 entry for ${asset_name} in SHA256SUMS.txt"
  fi

  actual=$(sha256_file "${archive_file}")
  if [[ "${actual}" != "${expected}" ]]; then
    die "SHA-256 mismatch for ${asset_name} (expected ${expected}, got ${actual})"
  fi
}

check_tar_safety() {
  local archive="$1"
  local count=0
  local line first

  if ! tar -tzf "${archive}" >/dev/null 2>&1; then
    die "failed to list tar archive: ${archive}"
  fi
  # Validate paths directly from the plain listing.
  while IFS= read -r line; do
    count=$((count + 1))
    if [[ "${count}" -gt "${MAX_ARCHIVE_ENTRIES}" ]]; then
      die "archive has too many entries (>${MAX_ARCHIVE_ENTRIES})"
    fi
    case "${line}" in
      /*|*../*|..|*/..|*\\..\\*)
        die "refusing archive containing unsafe path: ${line}"
        ;;
    esac
  done < <(tar -tzf "${archive}")

  # Validate entry types from the verbose listing: first char must be
  # '-' (regular) or 'd' (directory); reject 'l'/'h'/devices/etc.
  while IFS= read -r line; do
    if [[ -z "${line}" ]]; then
      continue
    fi
    first="${line:0:1}"
    case "${first}" in
      -|d) ;;
      *)
        die "refusing archive containing non-regular entry: ${line}"
        ;;
    esac
  done < <(tar -tvzf "${archive}")
}

extract_archive() {
  local archive="$1"
  local ext="$2"
  local dest_dir="$3"
  mkdir -p -- "${dest_dir}"

  if [[ "${ext}" = "tar.gz" ]]; then
    check_tar_safety "${archive}"
    tar -xzf "${archive}" -C "${dest_dir}"
  elif [[ "${ext}" = "zip" ]]; then
    if command -v unzip >/dev/null 2>&1; then
      local bad bad_link
      bad=$(unzip -Z1 "${archive}" | grep -E '(^/|^\.\./|/\.\./|/\.\.$|^\.\.$|^[A-Za-z]:)' || true)
      if [[ -n "${bad}" ]]; then
        die "refusing zip containing unsafe path: ${bad}"
      fi
      # Reject symlink entries: in `unzip -Z` verbose output the mode
      # column of a symlink starts with 'l' (e.g. lrwxrwxrwx).
      bad_link=$(unzip -Z "${archive}" 2>/dev/null | grep -E '^l' || true)
      if [[ -n "${bad_link}" ]]; then
        die "refusing zip containing symlink entry: ${bad_link}"
      fi
      unzip -q -o "${archive}" -d "${dest_dir}"
    elif command -v tar >/dev/null 2>&1; then
      # Fall back to tar (Windows ships bsdtar, which handles .zip).
      local bad_tar
      bad_tar=$(tar -tf "${archive}" 2>/dev/null | grep -E '(^/|^\.\./|/\.\./|/\.\.$|^\.\.$|^[A-Za-z]:)' || true)
      if [[ -n "${bad_tar}" ]]; then
        die "refusing zip containing unsafe path: ${bad_tar}"
      fi
      tar -xf "${archive}" -C "${dest_dir}"
    else
      die "either unzip or tar is required to extract .zip archives"
    fi
  else
    die "unsupported archive format: ${ext}"
  fi
}

main() {
  parse_args "$@"

  if [[ "${SHOW_HELP}" -eq 1 ]]; then
    usage
    exit 0
  fi

  local tmp_base="${TMPDIR:-/tmp}"
  TMP_DIR=$(mktemp -d "${tmp_base%/}/usage-left-install.XXXXXX")

  if [[ -z "${VERSION}" ]]; then
    local latest_file="${TMP_DIR}/latest.txt"
    download_file "${LATEST_URL}" "${latest_file}" "${MAX_LATEST_BYTES}"
    VERSION=$(cat -- "${latest_file}")
  fi

  local tag bare_version
  tag=$(validate_tag "${VERSION}")
  bare_version="${tag#v}"

  local platform os arch libc_suffix ext bin_suffix
  platform=$(detect_platform)
  IFS='|' read -r os arch libc_suffix ext bin_suffix <<< "${platform}"

  local bin_dir
  if [[ -n "${BIN_DIR}" ]]; then
    bin_dir="${BIN_DIR}"
  elif [[ -n "${INSTALL_DIR}" ]]; then
    bin_dir="${INSTALL_DIR%/}/bin"
  elif [[ -n "${XDG_BIN_HOME:-}" ]]; then
    bin_dir="${XDG_BIN_HOME}"
  elif [[ "${os}" = "windows" ]]; then
    if [[ -n "${LOCALAPPDATA:-}" ]] && command -v cygpath >/dev/null 2>&1; then
      bin_dir="$(cygpath -u "${LOCALAPPDATA}")/Programs/bin"
    else
      bin_dir="${HOME}/AppData/Local/Programs/bin"
    fi
  else
    bin_dir="${HOME}/.local/bin"
  fi
  if [[ "${bin_dir}" != "/" ]]; then
    bin_dir="${bin_dir%/}"
  fi

  local asset_name="${BIN_NAME}-${bare_version}-${os}-${arch}${libc_suffix}.${ext}"
  local base_trimmed="${RELEASE_BASE%/}"
  local archive_url="${base_trimmed}/${tag}/${asset_name}"
  local sums_url="${base_trimmed}/${tag}/SHA256SUMS.txt"

  local sums_file="${TMP_DIR}/SHA256SUMS.txt"
  local archive_file="${TMP_DIR}/${asset_name}"
  local extract_dir="${TMP_DIR}/extract"

  log "downloading ${asset_name} (${tag})"
  download_file "${sums_url}" "${sums_file}" "${MAX_SUMS_BYTES}"
  download_file "${archive_url}" "${archive_file}" "${MAX_ARCHIVE_BYTES}"

  log "verifying SHA-256 checksum"
  verify_checksum "${sums_file}" "${archive_file}" "${asset_name}"

  extract_archive "${archive_file}" "${ext}" "${extract_dir}"

  local bin_filename="${BIN_NAME}${bin_suffix}"
  local extracted_bin=""
  if [[ -f "${extract_dir}/${bin_filename}" && ! -L "${extract_dir}/${bin_filename}" ]]; then
    extracted_bin="${extract_dir}/${bin_filename}"
  else
    extracted_bin=$(find "${extract_dir}" -maxdepth 2 -type f -name "${bin_filename}" | head -n 1 || true)
  fi
  if [[ -z "${extracted_bin}" || ! -f "${extracted_bin}" || -L "${extracted_bin}" ]]; then
    die "expected binary '${bin_filename}' not found in archive"
  fi

  mkdir -p -- "${bin_dir}"
  local target_bin="${bin_dir}/${bin_filename}"
  local staged_bin="${bin_dir}/.${bin_filename}.tmp.$$"
  cp -- "${extracted_bin}" "${staged_bin}"
  chmod 0755 "${staged_bin}"
  mv -f -- "${staged_bin}" "${target_bin}"

  log "installed ${target_bin} (${tag})"

  if [[ "${NO_MODIFY_PATH}" -eq 0 ]]; then
    case ":${PATH:-}:" in
      *":${bin_dir}:"*) ;;
      *)
        # shellcheck disable=SC2016 # $PATH is intentionally literal in the hint
        printf 'Add %s to your PATH:\n  export PATH="%s:$PATH"\n' "${bin_dir}" "${bin_dir}" >&2
        ;;
    esac
  fi
}

main "$@"
