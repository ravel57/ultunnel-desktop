#!/usr/bin/env bash
# Ultunnel Desktop • AppImage x86-64 • Debian 12 / Astra Linux 1.8.6
# Запуск из корня проекта. Скрипт можно хранить в src-tauri/linux/bundle/.
set -Eeuo pipefail
export LC_ALL=C
triple=x86_64-unknown-linux-gnu
sidecar="src-tauri/bin/sing-box-$triple"
cronet=src-tauri/bin/libcronet.so

die() { printf 'Ошибка: %s\n' "$*" >&2; exit 1; }
usage() {
  cat <<'HELP'
bash package-linux-v2.sh [--target x86_64-unknown-linux-gnu] [--sing-box /path/to/sing-box]
bash package-linux-v2.sh --audit /path/to/squashfs-root

Сборка из корня проекта с package.json и src-tauri/.
При наличии только package-lock.json используется npm ci. Также поддерживаются Yarn и pnpm.
Если оба отсутствуют, используется Yarn Classic во временной копии.
По умолчанию берутся два готовых файла из src-tauri/bin/:
  sing-box-x86_64-unknown-linux-gnu  и  libcronet.so
--sing-box указывает на локальный репозиторий sing-box для сборки обоих файлов.
Результат: dist-appimage/astra-1.8.6/*.AppImage и SHA256.
--audit проверяет распакованную директорию локально (python3, readelf, Linux amd64).
HELP
}

# Проверяем именно требования ELF, исключая символы, которые библиотека экспортирует.
audit() {
  python3 - "$1" <<'PY'
from pathlib import Path
import re, subprocess, sys
root = Path(sys.argv[1]).resolve()
if not root.is_dir():
    sys.exit("Нет каталога для проверки: " + str(root))
def info(p):
    return subprocess.check_output(["readelf","-W","-V",str(p)], text=True,
                                   errors="replace", stderr=subprocess.DEVNULL)
def key(s):
    return tuple(map(int, s.split("_",1)[1].split(".")))
def versions(s):
    return set(re.findall(r"Name: ((?:GLIBC|GLIBCXX|CXXABI)_[0-9]+(?:\.[0-9]+)*)\b", s))
base = Path("/usr/lib/x86_64-linux-gnu")
available = set()
for lib in ["libc.so.6","libm.so.6","libstdc++.so.6"]:
    p = base/lib
    if not p.exists():
        p = Path("/lib/x86_64-linux-gnu")/lib
    available.update(versions(info(p).split("Version needs section")[0]))
seen, bad, count = set(), 0, 0
for p in sorted(root.rglob("*")):
    if p.is_symlink() or not p.is_file():
        continue
    with p.open("rb") as f:
        if f.read(4) != b"\x7fELF":
            continue
    count += 1
    needed = versions(info(p).partition("Version needs section")[2])
    seen.update(needed)
    missing = needed - available
    if missing:
        bad += 1
        print(p.relative_to(root), "=>", ", ".join(sorted(missing)), file=sys.stderr)
if not count:
    sys.exit("ELF-файлы не найдены")
print("ELF:", count)
for prefix in ["GLIBC_", "GLIBCXX_", "CXXABI_"]:
    def peak(items):
        return max((v for v in items if v.startswith(prefix)), key=key, default="-")
    print("Требуется", peak(seen), "| в системе", peak(available))
if bad:
    sys.exit("Файлов с неподдерживаемыми версиями: " + str(bad))
PY
}

# Вызывается в рабочей копии внутри контейнера. Исходный проект смонтирован только для чтения.
install_frontend() {
  local spec manager yv
  spec=$(node -p "require('./package.json').packageManager || ''")
  if [[ ( -f package-lock.json || -f npm-shrinkwrap.json ) && ! -f yarn.lock && ! -f pnpm-lock.yaml ]]; then
    manager=npm
  elif [[ -n $spec ]]; then
    manager=${spec%%@*}
  elif [[ -f yarn.lock ]]; then
    manager=yarn
  elif [[ -f pnpm-lock.yaml ]]; then
    manager=pnpm
  elif [[ -f package-lock.json || -f npm-shrinkwrap.json ]]; then
    manager=npm
  else
    manager=yarn
  fi
  echo "Менеджер зависимостей: $manager"
  case $manager in
    yarn)
      if [[ -z $spec ]]; then
        if [[ -f .yarnrc.yml ]] || { [[ -f yarn.lock ]] && grep -q '^__metadata:' yarn.lock; }; then
          corepack install -g yarn@stable
        else
          corepack install -g yarn@1.22.22
        fi
      fi
      yv=$(yarn --version)
      echo "Yarn $yv"
      if [[ ! -f yarn.lock ]]; then
        echo 'Нет yarn.lock. Зависимости будут разрешены в контейнере.'
        YARN_ENABLE_IMMUTABLE_INSTALLS=false yarn install
      elif [[ $yv == 1.* ]]; then
        yarn install --frozen-lockfile
      else
        yarn install --immutable
      fi
      tauri_cmd=(yarn tauri)
      ;;
    npm)
      if [[ -f package-lock.json || -f npm-shrinkwrap.json ]]; then
        npm ci
      else
        npm install
      fi
      if node -e "process.exit(require('./package.json').scripts?.tauri ? 0 : 1)"; then
        tauri_cmd=(npm run tauri --)
      else
        tauri_cmd=(./node_modules/.bin/tauri)
      fi
      ;;
    pnpm)
      if [[ -f pnpm-lock.yaml ]]; then
        pnpm install --frozen-lockfile
      else
        pnpm install --no-frozen-lockfile
      fi
      tauri_cmd=(pnpm tauri)
      ;;
    *) die "Неизвестный packageManager в package.json: $spec" ;;
  esac
}

build_inside() {
  [[ -f /project/package.json && -d /out ]] || die 'Внутренний режим запускается только через Docker'
  [[ $(getconf GNU_LIBC_VERSION) == "glibc 2.36" ]] || die 'Ожидалась glibc 2.36'
  work=$(mktemp -d)
  export USER=builder LOGNAME=builder
  export HOME="$work/home" CARGO_HOME="$work/cargo" CARGO_TARGET_DIR="$work/target"
  export APPIMAGE_EXTRACT_AND_RUN=1 COREPACK_ENABLE_DOWNLOAD_PROMPT=0 COREPACK_ENABLE_AUTO_PIN=0
  mkdir -p "$HOME" "$CARGO_HOME" "$work/project"
  rsync -rlt --exclude=node_modules --exclude=target --exclude=dist --exclude=dist-appimage \
    --exclude=.git --exclude=/.yarn/unplugged --exclude=/.yarn/install-state.gz \
    --exclude=.pnp.cjs --exclude=.pnp.loader.mjs /project/ "$work/project/"
  cd "$work/project"
  chmod u+w . src-tauri
  mkdir -p src-tauri/bin
  if [[ -d /sing-source ]]; then
    rsync -rlt --exclude=.git /sing-source/ "$work/sing/"
    (
      cd "$work/sing"
      export CGO_ENABLED=0 GOOS=linux GOARCH=amd64 GOTOOLCHAIN=local
      tags=$(cat release/DEFAULT_BUILD_TAGS)
      flags="-X github.com/sagernet/sing-box/constant.Version=$SING_VERSION"
      # Только для сборки с badlinkname, как в данном проекте.
      if [[ ",$tags," == *,badlinkname,* ]]; then flags="-checklinkname=0 $flags"; fi
      go version
      go build -trimpath -tags "$tags,with_purego" -ldflags "$flags" \
        -o "$work/project/$sidecar" ./cmd/sing-box
      module=github.com/sagernet/cronet-go/lib/linux_amd64
      go mod download "$module"
      libdir=$(go list -m -f '{{.Dir}}' "$module")
      [[ -n $libdir ]] || die 'Не найден каталог модуля Cronet'
      install -m 0644 "$libdir/libcronet.so" "$work/project/$cronet"
    )
  fi
  for f in "$sidecar" "$cronet"; do
    [[ -s $f ]] && file -Lb "$f" | grep -q 'ELF 64-bit.*x86-64' || die "Нужен Linux amd64: $f"
  done
  chmod +x "$sidecar"
  mkdir -p "$work/precheck"
  ln "$sidecar" "$cronet" "$work/precheck/"
  audit "$work/precheck"
  node --version
  rustc --version
  local -a tauri_cmd
  install_frontend
  # Дополняем конфигурацию только на время сборки. externalBin уже задан проектом.
  overlay='{"bundle":{"active":true,"linux":{"appimage":{"files":{"/usr/bin/libcronet.so":"bin/libcronet.so"}}}}}'
  "${tauri_cmd[@]}" build --target "$triple" --bundles appimage --config "$overlay"
  shopt -s nullglob
  images=("$CARGO_TARGET_DIR/$triple/release/bundle/appimage/"*.AppImage)
  (( ${#images[@]} == 1 )) || die "Найдено AppImage: ${#images[@]}"
  image=${images[0]}
  cd "$work"
  chmod +x "$image"
  env -u APPIMAGE_EXTRACT_AND_RUN "$image" --appimage-extract >/dev/null
  [[ -x squashfs-root/usr/bin/sing-box ]] || die 'Проверь bundle.externalBin: ["bin/sing-box"]'
  [[ -s squashfs-root/usr/bin/libcronet.so ]] || die 'В AppImage нет libcronet.so рядом с sing-box'
  if ! find squashfs-root/usr -name 'lib*appindicator3.so*' -print | grep .; then
    echo 'Внимание: проверь наличие AppIndicator в целевой системе.' >&2
  fi
  audit squashfs-root
  name=$(basename "$image")
  echo "Проверка успешна. Копирую образ."
  install -m 0755 "$image" "/out/$name"
  (cd /out && sha256sum -- "$name" > "$name.sha256")
  echo "OK: dist-appimage/astra-1.8.6/$name"
}

case ${1:-} in
  --inside) build_inside; exit 0 ;;
  --audit) [[ $# == 2 ]] || die 'Укажи путь к squashfs-root'; audit "$2"; exit 0 ;;
  --help|-h) usage; exit 0 ;;
esac
sing=''
while (($#)); do
  case $1 in
    --target) [[ ${2:-} == "$triple" ]] || die "Поддерживается только $triple"; shift 2 ;;
    --sing-box) [[ -d ${2:-} ]] || die 'Укажи каталог sing-box'; sing=$(realpath "$2"); shift 2 ;;
    *) usage; die "Неизвестный параметр: $1" ;;
  esac
done
[[ -f package.json && -d src-tauri ]] || die "В $PWD нужны package.json и каталог src-tauri. Перейди в корень ultunnel-desktop."
for f in src-tauri/Cargo.toml src-tauri/tauri.conf.json; do
  [[ -f $f ]] || die "Не найден файл проекта $PWD/$f"
done
mounts=()
if [[ -n $sing ]]; then
  [[ -f "$sing/go.mod" && -f "$sing/release/DEFAULT_BUILD_TAGS" ]] || die 'Нужен корень sing-box'
  ver=$(git -C "$sing" describe --tags --always --dirty) || die 'Не удалось определить версию sing-box'
  mounts+=(-v "$sing:/sing-source:ro" -e "SING_VERSION=$ver")
else
  for f in "$sidecar" "$cronet"; do
    [[ -s $f ]] || die "Нет $f. Укажи --sing-box /путь/к/sing-box"
  done
fi
command -v docker >/dev/null || die 'Требуется Docker на машине сборки'
docker info >/dev/null || die 'Проверь доступ к Docker'
out="$PWD/dist-appimage/astra-1.8.6"
mkdir -p "$out"
builder=ultunnel-builder:bookworm-amd64
docker build --platform linux/amd64 -t "$builder" - <<'DOCKER'
FROM node:22-bookworm AS node
FROM golang:1.26.11-bookworm AS golang
FROM rust:1-bookworm
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules/ /usr/local/lib/node_modules/
COPY --from=golang /usr/local/go/ /usr/local/go/
ENV PATH="/usr/local/go/bin:${PATH}"
RUN ln -s /usr/local/lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
 && ln -s /usr/local/lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
 && npm install -g corepack@latest && corepack enable
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev libssl-dev \
    libayatana-appindicator3-dev librsvg2-dev libdbus-1-dev ca-certificates curl wget git \
    python3 rsync file binutils patchelf libfuse2 xdg-utils desktop-file-utils squashfs-tools \
    shared-mime-info libglib2.0-bin unzip zstd && rm -rf /var/lib/apt/lists/*
DOCKER
docker run --rm --platform linux/amd64 --user "$(id -u):$(id -g)" \
  -v "$PWD:/project:ro" -v "$out:/out" -v "$(realpath "$0"):/build.sh:ro" \
  "${mounts[@]}" "$builder" bash /build.sh --inside
