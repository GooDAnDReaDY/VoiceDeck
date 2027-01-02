#!/usr/bin/env python3
"""Fail-closed checks for the release configuration and workflow.

Run from the repository root:
    python3 scripts/check-release-config.py
"""

from __future__ import annotations

import base64
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
BASE_CONFIG = ROOT / "src-tauri" / "tauri.conf.json"
PUBLIC_CONFIG = ROOT / "src-tauri" / "tauri.public.conf.json"
RELEASE_WORKFLOW = ROOT / ".github" / "workflows" / "release.yml"
PINNED_ACTION = re.compile(r"uses:\s+[^@\s]+@[0-9a-f]{40}(?:\s|$)")


def fail(message: str) -> None:
    print(f"release-config: {message}", file=sys.stderr)
    raise SystemExit(1)


def load(path: pathlib.Path) -> dict:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        fail(f"cannot read {path.relative_to(ROOT)}: {exc}")


def updater(config: dict, label: str) -> dict:
    try:
        return config["plugins"]["updater"]
    except KeyError:
        fail(f"{label}: plugins.updater is missing")


def check_configs() -> None:
    base = load(BASE_CONFIG)
    public = load(PUBLIC_CONFIG)

    for label, config in (("tauri.conf.json", base), ("tauri.public.conf.json", public)):
        plugin = updater(config, label)
        if plugin.get("requireSignedVersion") is not True:
            fail(f"{label}: requireSignedVersion must be true")
        if plugin.get("allowDowngrades") is not False:
            fail(f"{label}: allowDowngrades must be false")
        endpoints = plugin.get("endpoints") or []
        if not endpoints:
            fail(f"{label}: updater endpoints must not be empty")

    public_plugin = updater(public, "tauri.public.conf.json")
    public_text = PUBLIC_CONFIG.read_text(encoding="utf-8")
    if "192." "168." in public_text or "http://" in public_text:
        fail("public config contains a LAN or cleartext endpoint")
    for endpoint in public_plugin.get("endpoints", []):
        if not endpoint.startswith("https://"):
            fail(f"public updater endpoint is not HTTPS: {endpoint}")
    if public_plugin.get("dangerousInsecureTransportProtocol") is True:
        fail("public config still enables dangerousInsecureTransportProtocol")
    if public.get("bundle", {}).get("createUpdaterArtifacts") is not False:
        fail("public config must build unsigned; release signing is a separate step")
    bundle = base.get("bundle") or {}
    if bundle.get("licenseFile") != "../LICENSE":
        fail("tauri.conf.json: bundle.licenseFile must point at ../LICENSE")
    resources = bundle.get("resources")
    if (
        not isinstance(resources, dict)
        or resources.get("../LICENSE") != "LICENSE"
        or resources.get("../THIRD_PARTY.md") != "THIRD_PARTY.md"
    ):
        fail("tauri.conf.json: bundle.resources must ship LICENSE and THIRD_PARTY.md")
    linux_conf = load(ROOT / "src-tauri" / "tauri.linux.conf.json")
    linux_resources = linux_conf.get("bundle", {}).get("resources")
    if (
        not isinstance(linux_resources, dict)
        or linux_resources.get("../LICENSE") != "LICENSE"
        or linux_resources.get("../THIRD_PARTY.md") != "THIRD_PARTY.md"
    ):
        fail("tauri.linux.conf.json: bundle.resources must keep LICENSE and THIRD_PARTY.md")
    deb_files = (
        linux_conf.get("bundle", {}).get("linux", {}).get("deb", {}).get("files") or {}
    )
    if deb_files.get("/usr/share/doc/voice-deck/copyright") != "../LICENSE":
        fail("tauri.linux.conf.json: Debian copyright file mapping is missing")
    if deb_files.get("/usr/share/doc/voice-deck/THIRD_PARTY.md") != "../THIRD_PARTY.md":
        fail("tauri.linux.conf.json: Debian THIRD_PARTY.md mapping is missing")


def check_installer_keys() -> None:
    base = load(BASE_CONFIG)
    pubkey = updater(base, "tauri.conf.json").get("pubkey")
    if not isinstance(pubkey, str):
        fail("tauri.conf.json: updater pubkey is missing")
    try:
        decoded = base64.b64decode(pubkey, validate=True).decode("utf-8")
        lines = [line.strip() for line in decoded.splitlines() if line.strip()]
        if len(lines) != 2:
            fail("tauri.conf.json: updater pubkey has an unexpected format")
        key_line = lines[1]
        raw = base64.b64decode(key_line, validate=True)
    except SystemExit:
        raise
    except Exception as exc:
        fail(f"tauri.conf.json: cannot decode updater pubkey: {exc}")
    if len(raw) != 42 or raw[:2] != b"Ed":
        fail("tauri.conf.json: updater pubkey is not an Ed25519 minisign key")
    key_id = raw[2:10].hex()
    der = base64.b64encode(
        bytes.fromhex("302a300506032b6570032100") + raw[10:]
    ).decode("ascii")

    install_sh = (ROOT / "scripts" / "install.sh").read_text(encoding="utf-8")
    for expected in (
        f'UPDATER_KEY_ID="{key_id}"',
        f'UPDATER_PUB_DER_B64="{der}"',
    ):
        if expected not in install_sh:
            fail(f"scripts/install.sh does not match the updater key: {expected}")
    install_ps1 = (ROOT / "scripts" / "install.ps1").read_text(encoding="utf-8")
    if f'$updaterPublicKeyLine = "{key_line}"' not in install_ps1:
        fail("scripts/install.ps1 does not match the updater public key")
    nsi = (ROOT / "src-tauri" / "installer" / "voicedeck.nsi").read_text(encoding="utf-8")
    if '!if /FileExists "${DLL_DIR}\\${NAME}"' not in nsi:
        fail("voicedeck.nsi CPU module check must use backslash paths or Windows makensis drops ggml-cpu modules")
    for expected in (
        'File "..\\..\\LICENSE"',
        'RECORD_INSTALLED "LICENSE"',
        'RECORD_INSTALLED "THIRD_PARTY.md"',
    ):
        if expected not in nsi:
            fail(f"voicedeck.nsi does not bundle or record license files: {expected}")


def check_powertoys_version() -> None:
    """The PowerToys plugin ships with its own Version fields (#707): they must
    match the app version, and the Homebrew tap script must stay wired."""
    version = load(ROOT / "package.json").get("version")
    if not isinstance(version, str) or not version:
        fail("package.json: version is missing")
    plugin = load(ROOT / "integrations" / "powertoys" / "VoiceDeck" / "plugin.json")
    if plugin.get("Version") != version:
        fail(
            "integrations/powertoys/VoiceDeck/plugin.json Version "
            f"{plugin.get('Version')!r} does not match package version {version!r}"
        )
    csproj = (
        ROOT / "integrations" / "powertoys" / "VoiceDeck" / "VoiceDeck.PowerToys.csproj"
    ).read_text(encoding="utf-8")
    found = re.search(r"<Version>([^<]+)</Version>", csproj)
    if not found or found.group(1).strip() != version:
        fail("PowerToys csproj <Version> does not match the package version")
    homebrew = (ROOT / ".github" / "workflows" / "homebrew.yml").read_text(encoding="utf-8")
    if "scripts/update-homebrew-tap.py" not in homebrew:
        fail("homebrew workflow no longer runs scripts/update-homebrew-tap.py")


def check_workflow() -> None:
    text = RELEASE_WORKFLOW.read_text(encoding="utf-8")
    if 'tag="${{' in text:
        fail("release tag is interpolated directly into a shell script")
    if "cp {} dist/" in text or "ls -lh dist" in text:
        fail("release assets are still copied to dist/")
    if "release-assets" not in text:
        fail("release workflow does not use release-assets/")
    if "Download macOS artifacts" not in text or "release-assets/*.dmg" not in text:
        fail("release workflow does not sign the macOS DMG in the sign job (#692)")
    if "tauri.public.conf.json" not in text:
        fail("release workflow does not use the public config")
    if "persist-credentials: false" not in text:
        fail("checkout credentials are persisted")
    if "windows-x86_64-nsis" not in text:
        fail("Windows updater manifest entry is missing")
    if "Verify installer payload includes CPU backends" not in text:
        fail("release workflow does not verify CPU backends inside the Windows installer")
    for marker in (
        "LICENSE",
        "THIRD_PARTY.md",
        "usr/share/doc/voice-deck/copyright",
        "Contents/Resources/LICENSE",
    ):
        if marker not in text:
            fail(f"release workflow does not verify bundled license artifact: {marker}")
    if "ggml-cpu-sse42.dll" not in text:
        fail("release workflow CPU payload guard does not name ggml-cpu-sse42.dll")
    for marker in (
        "VersionInfo.ProductVersion",
        "dpkg-deb -f",
        "CFBundleShortVersionString",
    ):
        if marker not in text:
            fail(f"release workflow does not verify packaged artifact version: {marker}")
    if "linux-x86_64-appimage" not in text or "linux-x86_64-deb" not in text:
        fail("Linux updater manifest entries are missing")
    if ".deb.sig" not in text:
        fail("release workflow does not collect the Debian signature")
    if "verify-updater-sig.sh" not in text:
        fail("release workflow does not cryptographically verify updater signatures")
    if "npm install --prefix" in text or "@tauri-apps/cli@2.13.0" in text:
        fail("release workflow still installs an unpinned Tauri CLI from the network")
    if "cp package.json package-lock.json" not in text:
        fail("release signer must install from the lockfile")
    pages = (ROOT / ".github" / "workflows" / "pages.yml").read_text(encoding="utf-8")
    for marker in (
        "preflight:",
        "test:e2e:demo",
        "verify-apt-pages.py",
        "needs.preflight.outputs.deploy == 'true'",
        "RELEASE_PRERELEASE",
        "--local-dir",
    ):
        if marker not in pages:
            fail(f"pages workflow is missing required release check: {marker}")
    deploy_at = pages.find("\n  deploy:")
    if deploy_at < 0:
        fail("pages workflow is missing the deploy job")
    deploy_job = pages[deploy_at:]
    if "actions/checkout@" not in deploy_job:
        fail("pages deploy job does not check out the verification script and APT keyring")
    if "packaging/apt/voicedeck.gpg" not in deploy_job:
        fail("pages deploy job does not pass the APT keyring to the verifier")
    local_verify = deploy_job.find("--local-dir")
    deploy_step = deploy_job.find("actions/deploy-pages@")
    if local_verify < 0 or deploy_step < 0 or local_verify > deploy_step:
        fail("pages workflow must verify staged APT data before deploying")
    if "release.prerelease" not in deploy_job and "release.prerelease" not in pages:
        fail("pages workflow does not reject prerelease deployments")
    for match in re.finditer(r"uses:\s+([^\s#]+)", text):
        ref = match.group(1)
        if ref.startswith("./"):
            continue
        if not re.search(r"@[0-9a-f]{40}$", ref):
            fail(f"action is not pinned to a commit SHA: {ref}")
    if len(PINNED_ACTION.findall(text)) == 0:
        fail("no pinned actions found")


def main() -> int:
    check_configs()
    check_installer_keys()
    check_powertoys_version()
    check_workflow()
    print("release-config: ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
