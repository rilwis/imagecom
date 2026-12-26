#!/bin/zsh
# ./build.sh        builds ../dist/Imagecom.app
# ./build.sh test   runs the tests
# ./build.sh dmg    builds the app, then .build/Imagecom.dmg, used to download and to update
set -euo pipefail
cd "${0:A:h}"
export MACOSX_DEPLOYMENT_TARGET=13.0
mkdir -p .build ../dist
cargo rustc --release --quiet --manifest-path ../shared/core/Cargo.toml --target-dir .build/core --lib --crate-type staticlib

flags=(-target arm64-apple-macosx13.0 -swift-version 5 -import-objc-header ../shared/core/core.h .build/core/release/libcore_img.a)
# A leftover file from an old Command Line Tools install breaks `import Foundation`.
# Hide it from the compiler instead of touching the system.
dir=/Library/Developer/CommandLineTools/usr/include/swift
if [[ -f $dir/module.modulemap && -f $dir/bridging.modulemap ]]; then
  : > .build/empty.modulemap
  print -r -- "{\"version\":0,\"case-sensitive\":false,\"roots\":[{\"type\":\"file\",\"name\":\"$dir/module.modulemap\",\"external-contents\":\"$PWD/.build/empty.modulemap\"}]}" > .build/overlay.yaml
  flags+=(-vfsoverlay .build/overlay.yaml -Xcc -ivfsoverlay -Xcc .build/overlay.yaml)
fi

if [[ ${1:-} == test ]]; then
  swiftc $flags -O Sources/Core/*.swift Tests/main.swift -o .build/tests
  exec .build/tests
fi

if [[ ! -f Resources/AppIcon.icns || ! -f ../win/icon.ico ]]; then
  swiftc $flags -parse-as-library Sources/Core/{Pixels,Compressor}.swift ../shared/icon/icon.swift -o .build/icon
  .build/icon Resources/AppIcon.icns ../win/icon.ico
fi

app=../dist/Imagecom.app
out=$app/Contents
rm -rf $app
mkdir -p $out/{MacOS,Resources}
swiftc $flags -Osize -wmo -Xlinker -dead_strip Sources/*/*.swift -o $out/MacOS/Imagecom
strip -x $out/MacOS/Imagecom
cp Resources/Info.plist $out/
cp Resources/AppIcon.icns $out/Resources/
cp ../shared/Licenses.txt $out/Resources/

# A fixed self-signed certificate: updates are accepted only when signed with the same one,
# and macOS keeps folder permissions between versions. Back up .signing; it is never committed.
kc=${PWD:h}/.signing/imagecom.keychain-db
if [[ ! -f $kc ]]; then
  mkdir -p ../.signing && chmod 700 ../.signing
  pass=$(uuidgen); (umask 077; print -r -- $pass > ../.signing/password)
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 7300 -subj "/CN=Imagecom Local" \
    -keyout ../.signing/key.pem -out ../.signing/cert.pem \
    -config <(printf '[req]\ndistinguished_name=d\nx509_extensions=e\n[d]\n[e]\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=critical,codeSigning\nbasicConstraints=critical,CA:false\n') 2>/dev/null
  /usr/bin/openssl pkcs12 -export -inkey ../.signing/key.pem -in ../.signing/cert.pem -out ../.signing/id.p12 -passout pass:$pass
  security create-keychain -p $pass $kc
  security import ../.signing/id.p12 -k $kc -P $pass -T /usr/bin/codesign >/dev/null
  security set-key-partition-list -S apple-tool:,apple: -s -k $pass $kc >/dev/null
  rm ../.signing/key.pem ../.signing/id.p12
fi
security unlock-keychain -p "$(<../.signing/password)" $kc
hash=$(/usr/bin/openssl x509 -in ../.signing/cert.pem -noout -fingerprint -sha1 | cut -d= -f2 | tr -d :)
# codesign only sees keychains on the search list: add ours, then restore the list.
old=("${(@f)$(security list-keychains -d user | sed -E 's/^ *"(.*)"$/\1/')}")
trap 'security list-keychains -d user -s $old' EXIT
security list-keychains -d user -s $old $kc
codesign --force --sign $hash --keychain $kc $app
du -sh $app

if [[ ${1:-} == dmg ]]; then
  # Resources/dmg-window is the .DS_Store with the window size and the place of the two icons.
  rm -rf .build/dmg .build/Imagecom.{dmg,zip}
  mkdir .build/dmg
  ditto $app .build/dmg/Imagecom.app
  ln -s /Applications .build/dmg/Applications
  cp Resources/dmg-window .build/dmg/.DS_Store
  hdiutil create -quiet -volname Imagecom -srcfolder .build/dmg -fs HFS+ -format ULMO .build/Imagecom.dmg
  # 1.1.3 and older update from a zip. Drop it after a few releases.
  ditto -c -k --keepParent $app .build/Imagecom.zip
  ls -l .build/Imagecom.{dmg,zip}
fi
