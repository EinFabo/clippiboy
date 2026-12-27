/** Small helpers for the banners, which are drawn without React: it would
 *  render on every frame. */

export function el(cls: string, parent?: Element, text?: string): HTMLDivElement {
  const made = document.createElement("div");
  made.className = cls;
  if (text !== undefined) made.textContent = text;
  parent?.append(made);
  return made;
}

type Attributes = Record<string, string | number>;

export function svg(tag: string, attributes: Attributes = {}, parent?: Element): SVGElement {
  const made = document.createElementNS("http://www.w3.org/2000/svg", tag);
  set(made, attributes);
  parent?.append(made);
  return made;
}

export function set(target: Element, attributes: Attributes) {
  for (const name in attributes) target.setAttribute(name, String(attributes[name]));
}

/** Lengths in px, the rest as it is. */
export function style(
  target: HTMLElement | SVGElement,
  values: Partial<Record<"left" | "right" | "top" | "width" | "height" | "borderRadius" | "fontSize", number>> &
    Partial<Record<"opacity" | "transform" | "transformOrigin" | "color" | "clipPath" | "visibility", string | number>>,
) {
  for (const [name, value] of Object.entries(values)) {
    const plain = typeof value === "string" || name === "opacity";
    const next = plain ? String(value) : `${value}px`;
    const declaration = target.style as unknown as Record<string, string>;
    // Writing what is there already would still count as a change.
    if (declaration[name] !== next) declaration[name] = next;
  }
}

/** Seen this much; at 0 it is not even painted. */
export function fade(target: HTMLElement | SVGElement, opacity: number) {
  style(target, { opacity, visibility: opacity <= 0 ? "hidden" : "visible" });
}

let ids = 0;
/** For what an SVG refers to by name. */
export const unique = (name: string) => `cb-${name}-${++ids}`;
