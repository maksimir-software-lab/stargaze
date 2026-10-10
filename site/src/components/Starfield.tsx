import { createSignal, onSettled } from "solid-js";

const STAR_COUNT = 3_600;
const STAR_SEED = 0x5eed_5747;
/// The sky turns around a pole above the top of the frame, like the app's welcome.
const DRIFT_RAD_PER_SECOND = 0.006;
const POLE_HEIGHT_FRACTION = -0.9;
const TWINKLE_RATE_PER_SECOND = 1.3;
const SATELLITE_INTERVAL_IN_MS = 5_200;
const SATELLITE_CROSSING_IN_MS = 9_000;
const SATELLITE_TRAIL_IN_MS = 1_400;
const SATELLITE_TRAIL_SAMPLES = 24;
const MAX_DEVICE_PIXEL_RATIO = 2;
const MILLISECONDS_PER_SECOND = 1_000;
const GOLDEN_ANGLE_RAD = 2.399_963;

type Star = {
  radiusFraction: number;
  angleRad: number;
  sizePx: number;
  brightness: number;
  phaseRad: number;
  tint: string;
};

type Satellite = {
  startedAtInMs: number;
  from: { x: number; y: number };
  to: { x: number; y: number };
};

const TINTS = ["#ffffff", "#dfe9ff", "#fff1dc", "#cfe0ff"] as const;
const TRAIL_FRACTIONS = Array.from(
  { length: SATELLITE_TRAIL_SAMPLES },
  (_, sample) => sample / SATELLITE_TRAIL_SAMPLES,
);

const nextRandom = (state: { value: number }) => {
  state.value = (state.value * 1_664_525 + 1_013_904_223) >>> 0;

  return state.value / 4_294_967_296;
};

const createStars = (): Star[] => {
  const random = { value: STAR_SEED };

  return Array.from({ length: STAR_COUNT }, (_, index) => {
    const brightness = nextRandom(random) ** 3;

    return {
      radiusFraction: Math.sqrt(nextRandom(random)),
      angleRad: index * GOLDEN_ANGLE_RAD + nextRandom(random),
      sizePx: 0.8 + brightness * 1.8,
      brightness: 0.25 + brightness * 0.75,
      phaseRad: nextRandom(random) * Math.PI * 2,
      tint: TINTS.at(Math.floor(nextRandom(random) * TINTS.length)) ?? "#ffffff",
    };
  });
};

const createSatellite = (startedAtInMs: number, width: number, height: number): Satellite => {
  const isLeftToRight = Math.random() > 0.5;
  const startY = height * (0.08 + Math.random() * 0.4);
  const endY = startY + height * (Math.random() * 0.3 - 0.1);

  return {
    startedAtInMs,
    from: { x: isLeftToRight ? -40 : width + 40, y: startY },
    to: { x: isLeftToRight ? width + 40 : -40, y: endY },
  };
};

const satellitePoint = (satellite: Satellite, timeInMs: number) => {
  const progress = (timeInMs - satellite.startedAtInMs) / SATELLITE_CROSSING_IN_MS;

  return {
    progress,
    x: satellite.from.x + (satellite.to.x - satellite.from.x) * progress,
    y: satellite.from.y + (satellite.to.y - satellite.from.y) * progress,
  };
};

const drawSatellite = (context: CanvasRenderingContext2D, satellite: Satellite, timeInMs: number) => {
  for (const fraction of TRAIL_FRACTIONS) {
    const point = satellitePoint(satellite, timeInMs - fraction * SATELLITE_TRAIL_IN_MS);

    context.globalAlpha = (1 - fraction) * 0.35;
    context.fillStyle = "#9fd6ff";
    context.fillRect(point.x, point.y, 1.2, 1.2);
  }

  const head = satellitePoint(satellite, timeInMs);

  context.globalAlpha = 0.95;
  context.fillStyle = "#d8efff";
  context.beginPath();
  context.arc(head.x, head.y, 1.4, 0, Math.PI * 2);
  context.fill();
};

/** A slowly turning, twinkling sky with the odd satellite crossing it. */
export const Starfield = () => {
  const [canvas, setCanvas] = createSignal<HTMLCanvasElement>();

  onSettled(() => {
    const maybeCanvas = canvas();
    const maybeContext = maybeCanvas?.getContext("2d");

    if (!maybeCanvas || !maybeContext) {
      return;
    }

    const element = maybeCanvas;
    const context = maybeContext;
    const stars = createStars();
    const isReducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const satellites: Satellite[] = [];
    const size = { width: 0, height: 0 };
    const frame = { handle: 0, lastSatelliteInMs: -SATELLITE_INTERVAL_IN_MS / 2 };

    const resize = () => {
      const pixelRatio = Math.min(window.devicePixelRatio, MAX_DEVICE_PIXEL_RATIO);

      size.width = element.clientWidth;
      size.height = element.clientHeight;
      element.width = Math.round(size.width * pixelRatio);
      element.height = Math.round(size.height * pixelRatio);
      context.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
    };

    const draw = (timeInMs: number) => {
      const seconds = isReducedMotion ? 0 : timeInMs / MILLISECONDS_PER_SECOND;
      const poleX = size.width * 0.5;
      const poleY = size.height * POLE_HEIGHT_FRACTION;
      // Stars fill the ring around the pole that the viewport looks into.
      const nearestRadius = -poleY;
      const farthestRadius = Math.hypot(size.width / 2, size.height - poleY);

      context.clearRect(0, 0, size.width, size.height);

      for (const star of stars) {
        const angleRad = star.angleRad + seconds * DRIFT_RAD_PER_SECOND;
        const radius = nearestRadius + star.radiusFraction * (farthestRadius - nearestRadius);
        const x = poleX + Math.cos(angleRad) * radius;
        const y = poleY + Math.sin(angleRad) * radius;

        if (x < -4 || y < -4 || x > size.width + 4 || y > size.height + 4) {
          continue;
        }

        const twinkle = 0.75 + 0.25 * Math.sin(seconds * TWINKLE_RATE_PER_SECOND + star.phaseRad);

        context.globalAlpha = star.brightness * twinkle;
        context.fillStyle = star.tint;
        context.fillRect(x - star.sizePx / 2, y - star.sizePx / 2, star.sizePx, star.sizePx);
      }

      if (!isReducedMotion && timeInMs - frame.lastSatelliteInMs > SATELLITE_INTERVAL_IN_MS) {
        frame.lastSatelliteInMs = timeInMs;
        satellites.push(createSatellite(timeInMs, size.width, size.height));
      }

      for (const satellite of satellites) {
        drawSatellite(context, satellite, timeInMs);
      }

      const activeSatellites = satellites.filter(
        (satellite) => satellitePoint(satellite, timeInMs - SATELLITE_TRAIL_IN_MS).progress < 1,
      );

      satellites.splice(0, satellites.length, ...activeSatellites);
      context.globalAlpha = 1;

      if (!isReducedMotion) {
        frame.handle = requestAnimationFrame(draw);
      }
    };

    resize();
    window.addEventListener("resize", resize);
    frame.handle = requestAnimationFrame(draw);

    return () => {
      cancelAnimationFrame(frame.handle);
      window.removeEventListener("resize", resize);
    };
  });

  return <canvas class="starfield" ref={setCanvas} aria-hidden="true" />;
};
