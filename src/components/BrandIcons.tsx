import React from "react";

export const TurboLaneLogo: React.FC<{ className?: string }> = ({
  className = "w-7 h-7",
}) => (
  <svg viewBox="0 0 64 64" fill="none" className={className}>
    <defs>
      <linearGradient id="tl-grad-1" x1="0" y1="0" x2="64" y2="64">
        <stop offset="0%" stopColor="#38bdf8" />
        <stop offset="100%" stopColor="#2563eb" />
      </linearGradient>
      <linearGradient id="tl-grad-2" x1="0" y1="0" x2="64" y2="64">
        <stop offset="0%" stopColor="#2dd4bf" />
        <stop offset="100%" stopColor="#3b82f6" />
      </linearGradient>
    </defs>
    <path
      d="M14 16L32 34L50 16"
      stroke="url(#tl-grad-1)"
      strokeWidth="6.5"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
    <path
      d="M14 31L32 49L50 31"
      stroke="url(#tl-grad-2)"
      strokeWidth="6.5"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
  </svg>
);

export const ChromeIcon: React.FC<{ className?: string }> = ({
  className = "w-6 h-6",
}) => (
  <svg viewBox="0 0 48 48" className={className}>
    <circle cx="24" cy="24" r="22" fill="#facc15" />
    <path d="M24 2A22 22 0 0 1 43.05 13H24a11 11 0 0 0-9.53 5.5L7.1 5.7A21.9 21.9 0 0 1 24 2Z" fill="#ef4444" />
    <path d="M7.1 5.7 16.5 22a11 11 0 0 0 9.5 13L18.4 45.3A22 22 0 0 1 7.1 5.7Z" fill="#22c55e" />
    <circle cx="24" cy="24" r="10.5" fill="#fff" />
    <circle cx="24" cy="24" r="8" fill="#3b82f6" />
  </svg>
);

export const EdgeIcon: React.FC<{ className?: string }> = ({
  className = "w-6 h-6",
}) => (
  <svg viewBox="0 0 48 48" className={className}>
    <defs>
      <linearGradient id="edge-a" x1="8" y1="8" x2="40" y2="40" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#38bdf8" />
        <stop offset="50%" stopColor="#0ea5e9" />
        <stop offset="100%" stopColor="#22c55e" />
      </linearGradient>
    </defs>
    <circle cx="24" cy="24" r="21" fill="url(#edge-a)" />
    <path
      d="M36 29c-2 5-8 8-14 7-7-1-12-7-11-14 1-6 6-10 12-10 5 0 9 3 10 7H22c-3 0-5 2-5 5 0 3 2 5 6 5h13Z"
      fill="#0c4a6e"
      fillOpacity="0.45"
    />
    <path
      d="M14 28c0-6 5-11 11-11 4 0 8 2 10 6-2-7-9-12-16-11-9 1-15 9-14 18 1 8 8 14 17 14 6 0 12-3 15-8-5 2-11 2-16-1-4-2-7-4-7-7Z"
      fill="#2dd4bf"
      fillOpacity="0.65"
    />
  </svg>
);

export const FirefoxIcon: React.FC<{ className?: string }> = ({
  className = "w-6 h-6",
}) => (
  <svg viewBox="0 0 48 48" className={className}>
    <defs>
      <linearGradient id="ff-a" x1="6" y1="6" x2="42" y2="42" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#f97316" />
        <stop offset="55%" stopColor="#ef4444" />
        <stop offset="100%" stopColor="#7c3aed" />
      </linearGradient>
    </defs>
    <circle cx="24" cy="24" r="21" fill="url(#ff-a)" />
    <circle cx="25" cy="25" r="10" fill="#4f46e5" />
    <path
      d="M12 18c2-6 8-10 15-9-5 2-7 5-6 9 1 5 6 7 11 5 3-1 6-4 7-7 2 5 1 12-3 17-5 6-14 7-20 2-6-4-7-11-4-17Z"
      fill="#fbbf24"
      fillOpacity="0.88"
    />
  </svg>
);

export const BraveIcon: React.FC<{ className?: string }> = ({
  className = "w-6 h-6",
}) => (
  <svg viewBox="0 0 48 48" className={className}>
    <defs>
      <linearGradient id="brave-a" x1="8" y1="6" x2="40" y2="44" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#fb542b" />
        <stop offset="100%" stopColor="#e11d48" />
      </linearGradient>
    </defs>
    <path
      d="M24 4 L39 10 L42 22 L37 36 L24 44 L11 36 L6 22 L9 10 Z"
      fill="url(#brave-a)"
    />
    <path
      d="M24 11 L34 15 L35 23 L30 33 L24 37 L18 33 L13 23 L14 15 Z"
      fill="#fff"
      fillOpacity="0.92"
    />
    <path
      d="M18 19 L22 22 L19 25 L24 31 L29 25 L26 22 L30 19 L24 16 Z"
      fill="#fb542b"
    />
  </svg>
);
