import DOMPurify from "dompurify";
import { marked } from "marked";
import type { WorkItem } from "./store";

function openInNewTab(link: Element) {
	link.setAttribute("target", "_blank");
	link.setAttribute("rel", "noopener");
}

DOMPurify.addHook("afterSanitizeAttributes", (node) => {
	if (node.tagName === "A") openInNewTab(node);
});

/** The content comes from strangers, so it may style nothing, load nothing and submit nothing. */
const RULES = {
	USE_PROFILES: { html: true },
	FORBID_TAGS: ["style", "form", "button", "select", "textarea", "dialog"],
	FORBID_ATTR: ["style", "class", "id", "name", "background", "popover"],
	ALLOW_DATA_ATTR: false,
};

function placeholder(label: string, url: string) {
	const link = document.createElement("a");
	link.className = "image-placeholder";
	link.href = url;
	link.textContent = `🖼 ${label} · open it in the tracker`;
	openInNewTab(link);
	return link;
}

/** `url` is the work item's page: relative links start there, and so do its images. */
export function renderContent(
	body: string,
	format: WorkItem["bodyFormat"],
	url: string,
) {
	let content: DocumentFragment | null = null;
	try {
		const html =
			format === "html"
				? body
				: marked.parse(body, { async: false, gfm: true });
		content = DOMPurify.sanitize(html, { ...RULES, RETURN_DOM_FRAGMENT: true });
	} catch {
		// marked recurses once per nested quote or list, so a stranger's text can overflow the stack.
	}
	if (!content) return "The factory could not read this description.";
	for (const link of content.querySelectorAll("a[href]")) {
		const href = link.getAttribute("href") ?? "";
		if (URL.canParse(href, url)) {
			link.setAttribute("href", new URL(href, url).href);
		}
	}
	for (const media of content.querySelectorAll("video, audio")) {
		media.replaceWith(placeholder("Recording", url));
	}
	for (const image of content.querySelectorAll("img, input[src]")) {
		const label = image.getAttribute("alt") || "Image";
		image.replaceWith(placeholder(label, url));
	}
	for (const node of content.querySelectorAll("[src], [srcset]")) node.remove();
	return content;
}
