class Voicedeck < Formula
  desc "Local-first voice-to-text for Windows and Linux"
  homepage "https://github.com/goodandready/voicedeck"
  version "0.1.113"
  license "GPL-3.0-or-later"

  on_macos do
    odie "VoiceDeck macOS builds are not released yet (see issue #84)."
  end

  on_linux do
    url "https://github.com/goodandready/voicedeck/releases/download/v#{version}/VoiceDeck_#{version}_amd64.AppImage"
    sha256 "28ed9cf2800b443d1df44977617446642bafd92df6e02a78bc9452c533c10f4d"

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
