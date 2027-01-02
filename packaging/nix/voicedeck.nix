{ lib, appimageTools, fetchurl }:

let
  pname = "voicedeck";
  version = "0.2.13";
  src = fetchurl {
    url = "https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/v${version}/VoiceDeck_${version}_amd64.AppImage";
    hash = "sha256-JGuxKS8pdR0qnYZcafT7dBGaIntM/gNPayQiJLHbP3Y=";
  };
  appimageContents = appimageTools.extractType2 {
    inherit pname version src;
  };
in
appimageTools.wrapType2 {
  inherit pname version src;

  extraInstallCommands = ''
    install -m 444 -D ${appimageContents}/VoiceDeck.desktop $out/share/applications/voicedeck.desktop
    install -m 444 -D ${appimageContents}/voicedeck.png $out/share/icons/hicolor/512x512/apps/voicedeck.png
    substituteInPlace $out/share/applications/voicedeck.desktop \
      --replace-fail 'Exec=voicedeck' "Exec=$out/bin/voicedeck"
  '';

  meta = with lib; {
    description = "Local-first voice-to-text for Windows, Linux, and macOS";
    homepage = "https://voicedeck.dev";
    license = licenses.gpl3Plus;
    platforms = [ "x86_64-linux" ];
    mainProgram = "voicedeck";
    sourceProvenance = with sourceTypes; [ binaryNativeCode ];
  };
}
