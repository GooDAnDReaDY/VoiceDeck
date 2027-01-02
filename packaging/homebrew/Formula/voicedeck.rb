class Voicedeck < Formula
  desc "Local-first voice-to-text for Windows, Linux, and macOS"
  homepage "https://voicedeck.dev"
  version "0.2.13"
  license "GPL-3.0-or-later"

  livecheck do
    url :stable
    strategy :github_latest
  end

  on_macos do
    odie "On macOS (Apple Silicon), install the cask instead: brew install --cask GooDAnDReaDY/voicedeck/voicedeck"
  end

  on_linux do
    url "https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/v#{version}/VoiceDeck_#{version}_amd64.AppImage"
    sha256 "246bb1292f29751d2a9d865c69f4fb74119a227b4cfe034f6b242224b1db3f76"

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
