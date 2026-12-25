#!/bin/sh
# Prints the Homebrew formula for the release of the given tag, with the checksums from the given
# SHA256SUMS file.
set -eu

tag=$1
sums=$2
url=https://github.com/kurokeita/agents_farm/releases/download/$tag

sha() {
	asset=agents_farm-$tag-$1.tar.gz
	if ! line=$(grep -Ex "[0-9a-f]{64}  $asset" "$sums"); then
		echo "$sums has no checksum for $asset" >&2
		exit 1
	fi
	echo "${line%% *}"
}

# Not inside the formula text: there, a failed lookup would not stop the script.
macos_intel=$(sha x86_64-apple-darwin)
macos_arm=$(sha aarch64-apple-darwin)
linux_intel=$(sha x86_64-unknown-linux-gnu)
linux_arm=$(sha aarch64-unknown-linux-gnu)

cat <<EOF
class AgentsFarm < Formula
  desc "Local factory that runs Claude agents on tracker work items"
  homepage "https://github.com/kurokeita/agents_farm"
  version "${tag#v}"
  license "AGPL-3.0-only"

  on_macos do
    on_intel do
      url "$url/agents_farm-$tag-x86_64-apple-darwin.tar.gz"
      sha256 "$macos_intel"
    end
    on_arm do
      url "$url/agents_farm-$tag-aarch64-apple-darwin.tar.gz"
      sha256 "$macos_arm"
    end
  end

  on_linux do
    on_intel do
      url "$url/agents_farm-$tag-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_intel"
    end
    on_arm do
      url "$url/agents_farm-$tag-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_arm"
    end
  end

  def install
    bin.install "agents_farm"
  end

  test do
    port = free_port

    ENV["AGENTS_FARM_DATA_DIR"] = testpath.to_s
    ENV["AGENTS_FARM_PORT"] = port.to_s
    with_test_process(bin/"agents_farm") do
      output = shell_output("curl --silent --retry 5 --retry-connrefused http://127.0.0.1:#{port}")
      assert_match "<title>Agents Farm</title>", output
    end
  end
end
EOF
