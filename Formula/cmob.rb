class Cmob < Formula
  desc "Watch and control your cmux terminals and coding agents from a phone"
  homepage "https://github.com/chavisnguyen/cmob"
  version "1.0.5"
  license "MIT"

  # This file is generated from packaging/homebrew/cmob.rb.template by the
  # "bump-tap" job of .github/workflows/release.yml on every published Release.
  # Do not edit it by hand.
  livecheck do
    url :homepage
    strategy :github_latest
  end

  # Apple Silicon only. url is top-level (not in on_macos/on_arm) so brew can load
  # the formula for every platform tag; depends_on blocks unsupported installs.
  depends_on :macos
  depends_on arch: :arm64
  url "https://github.com/chavisnguyen/cmob/releases/download/v1.0.5/cmob-macos-arm64"
  sha256 "ea2e7d76ddeb365239aeb27ac88ad5efed55bc988c7a9cf3a43250559482410a"

  def install
    # asset = Hardware::CPU.arm? ? "cmob-macos-arm64" : "cmob-macos-x64"
    asset = "cmob-macos-arm64"
    bin.install asset => "cmob"
  end

  def caveats
    <<~EOS
      Next steps, in a terminal inside cmux:
        cmob setup            # one time: token, autostart, gateway
        cmob qr --tailscale   # pair your phone
      Needs the cmux app and Tailscale. Run `cmob status` if anything looks off.
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/cmob --version")
  end
end
