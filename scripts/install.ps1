# VoiceDeck one-command installer for Windows.
#
#   irm https://raw.githubusercontent.com/GooDAnDReaDY/VoiceDeck/main/scripts/install.ps1 | iex
#
# Downloads the latest NSIS installer from GitHub Releases, verifies its
# SHA-256 against the release SHA256SUMS and its pinned minisign updater
# signature, then runs the per-user silent installer. No administrator rights
# are required.
param(
  [string]$Version = $env:VOICEDECK_VERSION,
  # Runs the RFC 8032 / RFC 7693 known-answer vectors for the signature code
  # below and exits without touching the network (#715).
  [switch]$SelfTest
)

$ErrorActionPreference = "Stop"
$repo = "GooDAnDReaDY/VoiceDeck"

function Say([string]$Message) { Write-Host "==> $Message" }
function Fail([string]$Message) { throw "VoiceDeck install failed: $Message" }
function Download([string]$Uri, [string]$OutFile) {
  if ($PSVersionTable.PSVersion.Major -lt 6) {
    Invoke-WebRequest -Uri $Uri -OutFile $OutFile -UseBasicParsing
  } else {
    Invoke-WebRequest -Uri $Uri -OutFile $OutFile
  }
}

# The installer runs silently below, so it cannot ask: a running VoiceDeck
# would stop it with nothing changed. Fail here, with a message, instead.
if (-not $SelfTest -and (Get-Process -Name "voicedeck" -ErrorAction SilentlyContinue)) {
  Fail "VoiceDeck is running. Quit it from its tray icon (Quit) and run this command again."
}

# Pinned VoiceDeck updater minisign key (the same key embedded in the app's
# tauri.conf.json). Signatures are verified against this key, not against a
# key fetched from the release page.
$updaterPublicKeyLine = "RWRZ430Vkcw/EuaodOUl0XHP9tweR4S0WDammMKEIMCI9/T4/UQIx2+r"

function Initialize-VoiceDeckMinisign {
  if (-not ('VoiceDeckMinisign' -as [type])) {
    $signatureSource = @'
using System;
using System.Globalization;
using System.IO;
using System.Numerics;
using System.Security.Cryptography;
using System.Text;

public static class VoiceDeckMinisign
{
    private static readonly BigInteger P = BigInteger.Pow(2, 255) - 19;
    private static readonly BigInteger L = BigInteger.Pow(2, 252) + BigInteger.Parse("27742317777372353535851937790883648493");
    private static readonly BigInteger D = BigInteger.Parse("37095705934669439343138083508754565189542113879843219016388785533085940283555");
    private static readonly BigInteger I = BigInteger.Parse("19681161376707505956807079304988542015446066515923890162744021073123829784752");
    private static readonly BigInteger BX = BigInteger.Parse("15112221349535400772501151409588531511454012693041857206046113283949847762202");
    private static readonly BigInteger BY = BigInteger.Parse("46316835694926478169428394003475163141307993866256225615783033603165251855960");

    private struct Point
    {
        public BigInteger X, Y, Z, T;
    }

    private static BigInteger Mod(BigInteger a)
    {
        a %= P;
        if (a < 0) a += P;
        return a;
    }

    private static BigInteger ModL(BigInteger a)
    {
        a %= L;
        if (a < 0) a += L;
        return a;
    }

    private static BigInteger Inv(BigInteger a)
    {
        return BigInteger.ModPow(Mod(a), P - 2, P);
    }

    private static Point Identity()
    {
        Point p;
        p.X = 0; p.Y = 1; p.Z = 1; p.T = 0;
        return p;
    }

    private static Point Base()
    {
        Point p;
        p.X = BX; p.Y = BY; p.Z = 1; p.T = Mod(BX * BY);
        return p;
    }

    private static Point Add(Point p1, Point p2)
    {
        BigInteger a = Mod((p1.Y - p1.X) * (p2.Y - p2.X));
        BigInteger b = Mod((p1.Y + p1.X) * (p2.Y + p2.X));
        BigInteger c = Mod(p1.T * p2.T * (2 * D));
        BigInteger d = Mod(p1.Z * p2.Z * 2);
        BigInteger e = Mod(b - a);
        BigInteger f = Mod(d - c);
        BigInteger g = Mod(d + c);
        BigInteger h = Mod(b + a);
        Point r;
        r.X = Mod(e * f);
        r.Y = Mod(g * h);
        r.T = Mod(e * h);
        r.Z = Mod(f * g);
        return r;
    }

    private static Point Double(Point p1)
    {
        BigInteger a = Mod(p1.X * p1.X);
        BigInteger b = Mod(p1.Y * p1.Y);
        BigInteger c = Mod(2 * p1.Z * p1.Z);
        BigInteger h = Mod(a + b);
        BigInteger e = Mod(h - Mod((p1.X + p1.Y) * (p1.X + p1.Y)));
        BigInteger g = Mod(a - b);
        BigInteger f = Mod(c + g);
        Point r;
        r.X = Mod(e * f);
        r.Y = Mod(g * h);
        r.T = Mod(e * h);
        r.Z = Mod(f * g);
        return r;
    }

    private static Point ScalarMult(Point p, BigInteger n)
    {
        Point result = Identity();
        Point addend = p;
        while (n > 0)
        {
            if ((n & 1) == 1) result = Add(result, addend);
            addend = Double(addend);
            n >>= 1;
        }
        return result;
    }

    private static BigInteger FromLittleEndian(byte[] b)
    {
        byte[] copy = new byte[b.Length + 1];
        Array.Copy(b, copy, b.Length);
        return new BigInteger(copy);
    }

    private static bool Decompress(byte[] enc, out Point p)
    {
        p = Identity();
        if (enc.Length != 32) return false;
        byte[] yBytes = (byte[])enc.Clone();
        int sign = yBytes[31] >> 7;
        yBytes[31] &= 0x7f;
        BigInteger y = FromLittleEndian(yBytes);
        if (y >= P) return false;
        BigInteger y2 = Mod(y * y);
        BigInteger u = Mod(y2 - 1);
        BigInteger v = Mod(D * y2 + 1);
        BigInteger vInv = Inv(v);
        BigInteger x2 = Mod(u * vInv);
        BigInteger x = BigInteger.ModPow(x2, (P + 3) / 8, P);
        if (Mod(x * x) != x2) x = Mod(x * I);
        if (Mod(x * x) != x2) return false;
        if (x == 0 && sign == 1) return false;
        if ((int)(x & 1) != sign) x = Mod(-x);
        p.X = x; p.Y = y; p.Z = 1; p.T = Mod(x * y);
        return true;
    }

    private static bool SamePoint(Point a, Point b)
    {
        return Mod(a.X * b.Z) == Mod(b.X * a.Z) && Mod(a.Y * b.Z) == Mod(b.Y * a.Z);
    }

    private static byte[] Sha512(byte[] data)
    {
        using (SHA512 sha = SHA512.Create())
        {
            return sha.ComputeHash(data);
        }
    }

    public static bool VerifyEd25519(byte[] message, byte[] signature, byte[] publicKey)
    {
        if (signature == null || publicKey == null || signature.Length != 64 || publicKey.Length != 32) return false;
        byte[] rBytes = new byte[32];
        byte[] sBytes = new byte[32];
        Array.Copy(signature, 0, rBytes, 0, 32);
        Array.Copy(signature, 32, sBytes, 0, 32);
        BigInteger s = FromLittleEndian(sBytes);
        if (s >= L) return false;
        Point A;
        Point R;
        if (!Decompress(publicKey, out A)) return false;
        if (!Decompress(rBytes, out R)) return false;
        byte[] buffer = new byte[64 + message.Length];
        Array.Copy(rBytes, 0, buffer, 0, 32);
        Array.Copy(publicKey, 0, buffer, 32, 32);
        Array.Copy(message, 0, buffer, 64, message.Length);
        byte[] hBytes = Sha512(buffer);
        BigInteger h = ModL(FromLittleEndian(hBytes));
        Point left = ScalarMult(Base(), s);
        Point right = Add(R, ScalarMult(A, h));
        return SamePoint(left, right);
    }

    private static readonly ulong[] IV = new ulong[]
    {
        0x6a09e667f3bcc908UL, 0xbb67ae8584caa73bUL, 0x3c6ef372fe94f82bUL, 0xa54ff53a5f1d36f1UL,
        0x510e527fade682d1UL, 0x9b05688c2b3e6c1fUL, 0x1f83d9abfb41bd6bUL, 0x5be0cd19137e2179UL
    };

    private static readonly int[][] Sigma = new int[][]
    {
        new int[] {0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15},
        new int[] {14,10,4,8,9,15,13,6,1,12,0,2,11,7,5,3},
        new int[] {11,8,12,0,5,2,15,13,10,14,3,6,7,1,9,4},
        new int[] {7,9,3,1,13,12,11,14,2,6,5,10,4,0,15,8},
        new int[] {9,0,5,7,2,4,10,15,14,1,11,12,6,8,3,13},
        new int[] {2,12,6,10,0,11,8,3,4,13,7,5,15,14,1,9},
        new int[] {12,5,1,15,14,13,4,10,0,7,6,3,9,2,8,11},
        new int[] {13,11,7,14,12,1,3,9,5,0,15,4,8,6,2,10},
        new int[] {6,15,14,9,11,3,0,8,12,2,13,7,1,4,10,5},
        new int[] {10,2,8,4,7,6,1,5,15,11,9,14,3,12,13,0},
        new int[] {0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15},
        new int[] {14,10,4,8,9,15,13,6,1,12,0,2,11,7,5,3}
    };

    private static ulong RotateRight(ulong x, int n)
    {
        return (x >> n) | (x << (64 - n));
    }

    private static void Compress(ulong[] h, byte[] block, int offset, ulong t0, ulong t1, bool last)
    {
        ulong[] m = new ulong[16];
        for (int i = 0; i < 16; i++)
        {
            m[i] = BitConverter.ToUInt64(block, offset + i * 8);
        }
        ulong[] v = new ulong[16];
        for (int i = 0; i < 8; i++) { v[i] = h[i]; v[i + 8] = IV[i]; }
        v[12] ^= t0;
        v[13] ^= t1;
        if (last) v[14] = ~v[14];
        for (int r = 0; r < 12; r++)
        {
            int[] s = Sigma[r];
            G(v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
            G(v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
            G(v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
            G(v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
            G(v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
            G(v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
            G(v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
            G(v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
        }
        for (int i = 0; i < 8; i++) h[i] ^= v[i] ^ v[i + 8];
    }

    private static void G(ulong[] v, int a, int b, int c, int d, ulong x, ulong y)
    {
        v[a] = v[a] + v[b] + x;
        v[d] = RotateRight(v[d] ^ v[a], 32);
        v[c] = v[c] + v[d];
        v[b] = RotateRight(v[b] ^ v[c], 24);
        v[a] = v[a] + v[b] + y;
        v[d] = RotateRight(v[d] ^ v[a], 16);
        v[c] = v[c] + v[d];
        v[b] = RotateRight(v[b] ^ v[c], 63);
    }

    public static byte[] Blake2b512(byte[] data)
    {
        ulong[] h = (ulong[])IV.Clone();
        h[0] ^= 0x01010040UL;
        ulong t0 = 0, t1 = 0;
        int offset = 0;
        int len = data.Length;
        while (len - offset > 128)
        {
            t0 += 128;
            if (t0 < 128) t1++;
            Compress(h, data, offset, t0, t1, false);
            offset += 128;
        }
        int remaining = len - offset;
        byte[] block = new byte[128];
        if (remaining > 0) Array.Copy(data, offset, block, 0, remaining);
        t0 += (ulong)remaining;
        if (t0 < (ulong)remaining) t1++;
        Compress(h, block, 0, t0, t1, true);
        byte[] result = new byte[64];
        for (int i = 0; i < 8; i++)
        {
            byte[] word = BitConverter.GetBytes(h[i]);
            Array.Copy(word, 0, result, i * 8, 8);
        }
        return result;
    }

    private static byte[] DecodeBase64(string value)
    {
        return Convert.FromBase64String(value.Trim());
    }

    public static string VerifyMinisignString(string sigBase64, byte[] publicKeyLine, string version, string filePath)
    {
        try
        {
            string outer = Encoding.UTF8.GetString(DecodeBase64(sigBase64));
            string[] lines = outer.Replace("\r\n", "\n").Replace("\r", "\n").Split('\n');
            if (lines.Length < 4) return "signature must have four minisign lines";
            if (!lines[0].StartsWith("untrusted comment: ")) return "invalid minisign comment";
            if (!lines[2].StartsWith("trusted comment: ")) return "invalid trusted comment";
            byte[] sigLine = DecodeBase64(lines[1]);
            if (sigLine.Length != 74) return "invalid signature block length";
            if (sigLine[0] != 0x45 || sigLine[1] != 0x44) return "signature is not prehashed Ed25519";
            byte[] keyId = new byte[8];
            Array.Copy(sigLine, 2, keyId, 0, 8);
            byte[] expectedKeyId = new byte[8];
            Array.Copy(publicKeyLine, 2, expectedKeyId, 0, 8);
            for (int i = 0; i < 8; i++) if (keyId[i] != expectedKeyId[i]) return "signature was made with a different key";
            byte[] sig = new byte[64];
            Array.Copy(sigLine, 10, sig, 0, 64);
            byte[] globalSig = DecodeBase64(lines[3]);
            if (globalSig.Length != 64) return "invalid global signature length";
            string trusted = lines[2].Substring("trusted comment: ".Length);
            if (!(" " + trusted.Replace("\t", " ") + " ").Contains(" version:" + version + " ")) return "signature is for a different version";
            byte[] trustedBytes = Encoding.UTF8.GetBytes(trusted);
            byte[] globalMsg = new byte[64 + trustedBytes.Length];
            Array.Copy(sig, 0, globalMsg, 0, 64);
            Array.Copy(trustedBytes, 0, globalMsg, 64, trustedBytes.Length);
            if (publicKeyLine == null || publicKeyLine.Length != 42) return "invalid public key";
            byte[] pubKey = new byte[32];
            Array.Copy(publicKeyLine, 10, pubKey, 0, 32);
            if (!VerifyEd25519(globalMsg, globalSig, pubKey)) return "global signature is invalid";
            byte[] file = File.ReadAllBytes(filePath);
            byte[] hash = Blake2b512(file);
            if (!VerifyEd25519(hash, sig, pubKey)) return "file signature is invalid";
            return null;
        }
        catch (Exception ex)
        {
            return "signature verification error: " + ex.Message;
        }
    }
}
'@
    if ($PSVersionTable.PSVersion.Major -lt 6) {
      Add-Type -TypeDefinition $signatureSource -ReferencedAssemblies "System.Numerics"
    } else {
      Add-Type -TypeDefinition $signatureSource
    }
  }
}

function Assert-UpdaterSignature([string]$FilePath, [string]$SignaturePath, [string]$ExpectedVersion) {
  Initialize-VoiceDeckMinisign
  $sigBase64 = (Get-Content -Raw -LiteralPath $SignaturePath).Trim()
  $publicKeyLine = [Convert]::FromBase64String($updaterPublicKeyLine)
  $signatureError = [VoiceDeckMinisign]::VerifyMinisignString($sigBase64, $publicKeyLine, $ExpectedVersion, $FilePath)
  if ($signatureError) { Fail "updater signature check failed: $signatureError" }
}

function ConvertFrom-Hex([string]$hex) {
  $bytes = New-Object byte[] ($hex.Length / 2)
  for ($i = 0; $i -lt $bytes.Length; $i++) {
    $bytes[$i] = [Convert]::ToByte($hex.Substring($i * 2, 2), 16)
  }
  return ,$bytes
}

function ConvertTo-Hex([byte[]]$bytes) {
  return (($bytes | ForEach-Object { $_.ToString("x2") }) -join "")
}

if ($SelfTest) {
  # Known-answer vectors for the in-script signature code (#715): RFC 8032
  # section 7.1 (Ed25519 TEST 1, 2, 3) and RFC 7693 BLAKE2b-512.
  Initialize-VoiceDeckMinisign
  $failures = New-Object System.Collections.Generic.List[string]
  function Assert-Vector([string]$name, [bool]$ok) {
    if (-not $ok) { $script:failures.Add($name) }
  }

  $v1Pub = ConvertFrom-Hex "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
  $v1Sig = ConvertFrom-Hex "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
  Assert-Vector "ed25519-test1" ([VoiceDeckMinisign]::VerifyEd25519([byte[]]@(), $v1Sig, $v1Pub))
  Assert-Vector "ed25519-test1-bad-message" (-not [VoiceDeckMinisign]::VerifyEd25519([byte[]]@(1), $v1Sig, $v1Pub))
  $badSig = [byte[]]$v1Sig.Clone()
  $badSig[0] = $badSig[0] -bxor 1
  Assert-Vector "ed25519-test1-bad-signature" (-not [VoiceDeckMinisign]::VerifyEd25519([byte[]]@(), $badSig, $v1Pub))

  $v2Pub = ConvertFrom-Hex "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"
  $v2Sig = ConvertFrom-Hex "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
  Assert-Vector "ed25519-test2" ([VoiceDeckMinisign]::VerifyEd25519([byte[]]@(0x72), $v2Sig, $v2Pub))

  $v3Pub = ConvertFrom-Hex "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025"
  $v3Sig = ConvertFrom-Hex "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a"
  Assert-Vector "ed25519-test3" ([VoiceDeckMinisign]::VerifyEd25519((ConvertFrom-Hex "af82"), $v3Sig, $v3Pub))

  Assert-Vector "blake2b-empty" ((ConvertTo-Hex ([VoiceDeckMinisign]::Blake2b512([byte[]]@()))) -eq "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce")
  Assert-Vector "blake2b-abc" ((ConvertTo-Hex ([VoiceDeckMinisign]::Blake2b512([Text.Encoding]::ASCII.GetBytes("abc")))) -eq "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923")
  $big = New-Object byte[] 257
  for ($i = 0; $i -lt $big.Length; $i++) { $big[$i] = [byte]($i % 256) }
  Assert-Vector "blake2b-multi-block" ((ConvertTo-Hex ([VoiceDeckMinisign]::Blake2b512($big))) -eq "d8bfe068de0b4f9fa876a3f8024eb9f7b0029fd5dcf251199e065cee89e1a282c8dbf0442f2ade7294ac1c6be19b388dc990c34d8cb79f5f10c54fa813834fda")

  if ($failures.Count -gt 0) {
    throw ("signature self-test failed: " + ($failures -join ", "))
  }
  Write-Host "signature self-test passed"
  exit 0
}

try {
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
} catch {
  # PowerShell 7 already negotiates TLS correctly.
}

if ($Version) {
  $cleanVersion = $Version.TrimStart("v")
  if ($cleanVersion -notmatch '^\d+\.\d+\.\d+$') {
    throw "invalid VoiceDeck version: $Version"
  }
  $tag = "v$cleanVersion"
  $releaseApi = "https://api.github.com/repos/$repo/releases/tags/$tag"
} else {
  $releaseApi = "https://api.github.com/repos/$repo/releases/latest"
}

$headers = @{
  "User-Agent" = "VoiceDeck-install"
  "Accept" = "application/vnd.github+json"
}

Say "Resolving the latest VoiceDeck release"
$release = Invoke-RestMethod -Uri $releaseApi -Headers $headers
$tagName = [string]$release.tag_name
if ($tagName -notmatch '^v\d+\.\d+\.\d+$') { Fail "unexpected release tag: $tagName" }

$expectedInstaller = "VoiceDeck_$($tagName.TrimStart('v'))_x64-setup.exe"
$installerAsset = $release.assets |
  Where-Object { $_.name -eq $expectedInstaller } |
  Select-Object -First 1
$checksumAsset = $release.assets |
  Where-Object { $_.name -eq 'SHA256SUMS' } |
  Select-Object -First 1
$signatureAsset = $release.assets |
  Where-Object { $_.name -eq ($installerAsset.name + '.sig') } |
  Select-Object -First 1
if (-not $installerAsset) { Fail "no x64 Windows installer found in release $tagName" }
if (-not $checksumAsset) { Fail "SHA256SUMS not found in release $tagName" }
if (-not $signatureAsset) { Fail "updater signature not found for $($installerAsset.name)" }

$work = Join-Path ([IO.Path]::GetTempPath()) ("voicedeck-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $work -Force | Out-Null
$installer = Join-Path $work $installerAsset.name
$checksums = Join-Path $work "SHA256SUMS"
$signature = Join-Path $work ($installerAsset.name + ".sig")

try {
  Say "Downloading VoiceDeck $tagName ($($installerAsset.name))"
  Download $installerAsset.browser_download_url $installer
  Download $checksumAsset.browser_download_url $checksums
  Download $signatureAsset.browser_download_url $signature

  Say "Verifying SHA-256"
  $line = Get-Content -LiteralPath $checksums |
    Where-Object { ($_ -split '\s+')[1] -eq $installerAsset.name } |
    Select-Object -First 1
  if (-not $line) { Fail "installer is not listed in SHA256SUMS" }
  $expected = ($line.Trim() -split '\s+')[0].ToLowerInvariant()
  $actual = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($expected -ne $actual) {
    Fail "SHA-256 mismatch for $($installerAsset.name)"
  }

  Say "Verifying updater signature"
  Assert-UpdaterSignature -FilePath $installer -SignaturePath $signature -ExpectedVersion $tagName.TrimStart('v')

  Say "Running the per-user installer"
  $process = Start-Process -FilePath $installer -ArgumentList "/S" -Wait -PassThru
  if ($process.ExitCode -ne 0) {
    Fail "installer exited with code $($process.ExitCode)"
  }
  Say "VoiceDeck $tagName installed. Launch it from the Start menu or the tray icon."
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
