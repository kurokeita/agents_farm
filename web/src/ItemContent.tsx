import { useLayoutEffect, useRef } from "react";
import type { WorkItem } from "./store";
import { renderContent } from "./trackerContent";

export function ItemContent({
	body,
	format = "markdown",
	url,
}: {
	body: string;
	format?: WorkItem["bodyFormat"];
	url: string;
}) {
	const content = useRef<HTMLDivElement>(null);
	useLayoutEffect(() => {
		content.current?.replaceChildren(renderContent(body, format, url));
	}, [body, format, url]);
	return <div ref={content} className="item-content" />;
}
