import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// jsdom has no canvas drawing and logs an error on every call.
HTMLCanvasElement.prototype.getContext = () => null;

afterEach(cleanup);
