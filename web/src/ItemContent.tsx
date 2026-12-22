import { useLayoutEffect, useRef } from "react";
import { renderMarkdown } from "./trackerContent";

export function ItemContent({ body, url }: { body: string; url: string }) {
	const content = useRef<HTMLDivElement>(null);
	useLayoutEffect(() => {
		content.current?.replaceChildren(renderMarkdown(body, url));
	}, [body, url]);
	return <div ref={content} className="item-content" />;
}
