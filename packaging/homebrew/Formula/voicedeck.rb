class Voicedeck < Formula
  desc "Local-first voice-to-text for Windows and Linux"
  homepage "https://voicedeck.dev"
  version "0.2.6"
  license "GPL-3.0-or-later"

  livecheck do
    url :stable
    strategy :github_latest
  end

  on_macos do
    odie "VoiceDeck macOS builds are not released yet."
  end

  on_linux do
    url "https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/v#{version}/VoiceDeck_#{version}_amd64.AppImage"
    sha256 "c25ef9774734e6b50a089b0f089a52ddcc7dce780fbcd318c6b78d0765e71be9"

    def install
      bin.install "VoiceDeck_#{version}_amd64.AppImage" => "voicedeck"
      chmod 0755, bin/"voicedeck"
    end
  end

  test do
    assert_predicate bin/"voicedeck", :exist?
  end

  caveats <<~EOS
    VoiceDeck is a graphical desktop application. Start it from your
    application menu or run `voicedeck`. On systems without FUSE, run
    `voicedeck --appimage-extract-and-run`.
  EOS
end
