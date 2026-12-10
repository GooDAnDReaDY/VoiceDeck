export function LogoMark({ size = 26 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 96 96" aria-hidden="true" style={{ flexShrink: 0, display: "block" }}>
      <rect width="96" height="96" rx="22" fill="#141414" />
      <rect x="20" y="34" width="10" height="28" rx="5" fill="#eef0f5" />
      <rect x="36" y="22" width="10" height="52" rx="5" fill="#eef0f5" />
      <rect x="52" y="30" width="10" height="36" rx="5" fill="#eef0f5" />
      <rect x="68" y="38" width="10" height="20" rx="5" fill="#ff5c00" />
    </svg>
  );
}
