// Unused legacy animated mascot component from an earlier UI iteration.

import { motion } from "framer-motion";

interface PixelMascotProps {
  size?: number;
}

/**
 * Clean flat pixel-art cobalt-blue retro mini-monitor bot wearing a Santa cap,
 * gently hovering inside the frosted glass header bar.
 */
export function PixelMascot({ size = 30 }: PixelMascotProps) {
  return (
    <motion.div
      className="pixel-mascot-wrap"
      initial={{ opacity: 0, scale: 0.9 }}
      animate={{
        opacity: 1,
        scale: 1,
        y: [0.8, -3.2, 0.8],
        rotate: [-2, 2, -2],
      }}
      transition={{
        opacity: { duration: 0.16 },
        scale: { duration: 0.16 },
        y: { duration: 2.0, repeat: Infinity, ease: "easeInOut" },
        rotate: { duration: 3.2, repeat: Infinity, ease: "easeInOut" },
      }}
      whileHover={{ scale: 1.16, rotate: -8, y: -3.5, transition: { duration: 0.14 } }}
      data-tauri-drag-region
      aria-hidden="true"
    >
      <svg
        width={size}
        height={size}
        viewBox="0 0 22 22"
        shapeRendering="crispEdges"
        xmlns="http://www.w3.org/2000/svg"
      >
        {/* Tilted Santa cap draped neatly over the monitor's top-right */}
        <rect x="7" y="0" width="6" height="1" fill="#ef4444" />
        <rect x="5" y="1" width="10" height="1" fill="#ef4444" />
        <rect x="4" y="2" width="12" height="2" fill="#e53935" />
        <rect x="16" y="2" width="2" height="2" fill="#dc2626" />
        <rect x="3" y="4" width="14" height="2" fill="#dc2626" />
        <rect x="17" y="4" width="2" height="2" fill="#c62828" />
        {/* White pom-pom */}
        <rect x="18" y="6" width="2" height="2" fill="#ffffff" />
        {/* Crisp full-width white brim across the monitor top */}
        <rect x="2" y="6" width="16" height="2" fill="#ffffff" />

        {/* Crisp cobalt-blue pixel monitor shell (#2563eb) */}
        <rect x="2" y="8" width="16" height="9" fill="#2563eb" />
        <rect x="1" y="11" width="1" height="3" fill="#1d4ed8" />
        <rect x="18" y="11" width="1" height="3" fill="#1d4ed8" />

        {/* Recessed deep navy screen face */}
        <rect x="4" y="10" width="12" height="5" fill="#0f172a" />

        {/* Blinking white pixel eyes */}
        <motion.g
          animate={{ scaleY: [1, 1, 0.15, 1, 1] }}
          transition={{ duration: 4.2, repeat: Infinity, times: [0, 0.88, 0.92, 0.96, 1] }}
          style={{ transformOrigin: "10px 12.5px" }}
        >
          <rect x="6" y="11" width="2" height="3" fill="#ffffff" />
          <rect x="12" y="11" width="2" height="3" fill="#ffffff" />
        </motion.g>

        {/* Boxy monitor chin & tiny dangling feet */}
        <rect x="5" y="17" width="10" height="1" fill="#1d4ed8" />
        <rect x="6" y="18" width="2" height="2" fill="#2563eb" />
        <rect x="12" y="18" width="2" height="2" fill="#2563eb" />
      </svg>
    </motion.div>
  );
}
