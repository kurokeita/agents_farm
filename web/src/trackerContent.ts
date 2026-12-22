import DOMPurify from "dompurify";
import { marked } from "marked";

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
export function renderMarkdown(markdown: string, url: string) {
	const html = marked.parse(markdown, { async: false, gfm: true });
	const content = DOMPurify.sanitize(html, {
		...RULES,
		RETURN_DOM_FRAGMENT: true,
	});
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
