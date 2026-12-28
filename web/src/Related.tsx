import { Button } from "@base-ui/react/button";
import { Fragment, useEffect, useId, useState } from "react";
import { FormError } from "./FormError";
import {
	navigate,
	type RelatedItem,
	type RelatedOfKind,
	request,
	useFarm,
} from "./store";

function Title({ item, project }: { item: RelatedItem; project: number }) {
	const isShown = useFarm((s) =>
		s.farm.polls[project]?.workItems?.some(({ url }) => url === item.url),
	);
	const title = item.title ?? "Open it in the tracker";
	const shown = item.closed ? <s>{title}</s> : title;
	return isShown ? (
		<Button
			className="card-title"
			onClick={() => navigate(`/projects/${project}/work-items/${item.number}`)}
		>
			{shown}
		</Button>
	) : (
		<a className="card-title" href={item.url} target="_blank" rel="noopener">
			{shown}
		</a>
	);
}

/** Reads once, so the caller gives it a new `key` for a Refresh. */
export function Related({
	project,
	number,
}: {
	project: number;
	number: number;
}) {
	const heading = useId();
	const [answer, setAnswer] = useState<{
		body?: RelatedOfKind[];
		error?: string;
	}>();
	useEffect(() => {
		const path = `/api/projects/${project}/work-items/${number}/related`;
		request<RelatedOfKind[]>(path).then(setAnswer);
	}, [project, number]);

	if (!answer) return <p role="status">Reading the related work items…</p>;
	const { body = [], error } = answer;
	if (!error && body.length === 0) return null;
	return (
		<section className="related" aria-labelledby={heading}>
			<h3 id={heading}>Related</h3>
			<FormError
				error={error && `Could not read the related work items. ${error}`}
			/>
			{body.map(({ kind, items, unread }) => (
				<Fragment key={kind}>
					<h4>{`${kind} · ${items.length + unread}`}</h4>
					<ul className="cards">
						{items.map((item) => (
							<li key={item.url} className="card">
								<div className="chips">
									<span>
										#{item.number}
										{item.kind && ` · ${item.kind}`}
									</span>
									{item.state && (
										<span className={item.closed ? "chip passed" : "chip"}>
											{item.state}
										</span>
									)}
								</div>
								<Title item={item} project={project} />
							</li>
						))}
					</ul>
					{unread > 0 && (
						<small>
							{unread === 1
								? "1 more is in the tracker only."
								: `${unread} more are in the tracker only.`}
						</small>
					)}
				</Fragment>
			))}
		</section>
	);
}
