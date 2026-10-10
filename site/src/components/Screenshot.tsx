type ScreenshotProps = {
  source: string;
  alt: string;
  width: number;
  height: number;
  isFramed?: boolean;
};

/** An app screenshot in a soft-glowing frame that settles into place when revealed. */
export const Screenshot = (props: ScreenshotProps) => (
  <div class={["screenshot", { "is-framed": props.isFramed ?? true }]}>
    <img
      src={props.source}
      alt={props.alt}
      width={props.width}
      height={props.height}
      loading="lazy"
      decoding="async"
    />
  </div>
);
