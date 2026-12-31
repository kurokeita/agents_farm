import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// jsdom has no canvas drawing and logs an error on every call.
HTMLCanvasElement.prototype.getContext = () => null;

// Nor does it scroll.
Element.prototype.scrollIntoView = async () => ({ interrupted: false });

// jsdom has no media queries either: every one of them is off.
window.matchMedia = () =>
	Object.assign(new EventTarget(), { matches: false }) as MediaQueryList;

afterEach(cleanup);
