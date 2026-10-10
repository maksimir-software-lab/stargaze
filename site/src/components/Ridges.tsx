/** Two mountain ridges, as in the app icon, with a faint dusk glow along the horizon. */
export const Ridges = () => (
  <svg class="ridges" viewBox="0 0 1440 300" preserveAspectRatio="none" aria-hidden="true">
    <defs>
      <linearGradient id="dusk" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stop-color="#3a2a52" stop-opacity="0" />
        <stop offset="0.7" stop-color="#3a2a52" stop-opacity="0.28" />
      </linearGradient>
    </defs>
    <rect width="1440" height="160" fill="url(#dusk)" />
    <path
      d="M0 132 L90 108 L150 118 L230 84 L290 100 L370 62 L430 80 L500 58 L560 88 L640 70 L720 96 L790 74 L860 90 L930 52 L1000 78 L1080 66 L1150 92 L1230 72 L1300 98 L1380 84 L1440 96 L1440 300 L0 300 Z"
      fill="#12121f"
    />
    <path
      d="M0 210 L120 176 L200 192 L300 150 L380 172 L470 140 L560 182 L650 164 L740 196 L840 158 L930 180 L1020 150 L1110 186 L1200 168 L1300 198 L1380 178 L1440 188 L1440 300 L0 300 Z"
      fill="#050608"
    />
  </svg>
);
