import { type ReactNode, useEffect, useId, useState } from "react";
import { FormError } from "./FormError";
import { ItemContent } from "./ItemContent";
import {
	type Part,
	type ReviewThread,
	request,
	type ThreadsOfItem,
} from "./store";

export const at = (file: string, line: number | null) =>
	line === null ? file : `${file}:${line}`;

export const placeOf = ({ file, line }: ReviewThread) =>
	file ? at(file, line) : "the pull request";

export function TrackerLink({ url }: { url: string }) {
	return (
		<a href={url} target="_blank" rel="noopener">
			Open it in the tracker
		</a>
	);
}

export function ThreadComments({ thread }: { thread: ReviewThread }) {
	return thread.comments.map(({ author, body }, place) => (
		// biome-ignore lint/suspicious/noArrayIndexKey: a comment has no id, and the list never reorders
		<div key={place}>
			<b>{author}</b>
			<ItemContent body={body} url={thread.url} />
		</div>
	));
}

function Section<T>({
	name,
	part: { read, error },
	children,
}: {
	name: string;
	part: Part<T>;
	children: (row: T) => ReactNode;
}) {
	const heading = useId();
	return (
		<section aria-labelledby={heading}>
			<h3 id={heading}>{read ? `${name} · ${read.length}` : name}</h3>
			<FormError error={error && `Could not read this part. ${error}`} />
			<ul className="cards">
				{read?.map((row, place) => (
					// biome-ignore lint/suspicious/noArrayIndexKey: the list is read once and never reorders
					<li key={place} className="card thread">
						{children(row)}
					</li>
				))}
			</ul>
		</section>
	);
}

/** Reads once, so the caller gives it a new `key` for another work item and for a Refresh. */
export function Threads({
	project,
	number,
	url,
}: {
	project: number;
	number: number;
	url: string;
}) {
	const [answer, setAnswer] = useState<{
		body?: ThreadsOfItem;
		error?: string;
	}>();
	useEffect(() => {
		let gone = false;
		const path = `/api/projects/${project}/work-items/${number}/threads`;
		request<ThreadsOfItem>(path).then((read) => gone || setAnswer(read));
		return () => {
			gone = true;
		};
	}, [project, number]);

	const { comments, pullRequests = [] } = answer?.body ?? {};
	const isEmpty = [comments, ...pullRequests].every(
		(part) => part?.read?.length === 0,
	);
	return (
		<>
			<div role="status">
				{!answer && "Reading the comments and threads…"}
				{isEmpty &&
					"The work item has no comments and its pull requests have no review threads."}
			</div>
			<FormError
				error={
					answer?.error &&
					`Could not read the comments and threads. ${answer.error}`
				}
			/>
			{comments && !isEmpty && (
				<>
					<Section name="Work item comments" part={comments}>
						{(comment) => (
							<>
								<div className="chips">
									<b>{comment.author}</b>
									{/* Azure DevOps gives a comment no page of its own. */}
									{comment.url !== url && <TrackerLink url={comment.url} />}
								</div>
								<ItemContent {...comment} />
							</>
						)}
					</Section>
					{pullRequests.map((pullRequest) => (
						<Section
							key={pullRequest.url}
							name={`Review threads of #${pullRequest.url.split("/").at(-1)}`}
							part={pullRequest}
						>
							{(thread) => (
								<>
									<div className="chips">
										<b>{placeOf(thread)}</b>
										{thread.resolved && (
											<span className="chip passed">resolved</span>
										)}
										<TrackerLink url={thread.url} />
									</div>
									<ThreadComments thread={thread} />
									{thread.unread > 0 && (
										<small>
											{thread.unread === 1
												? "1 more comment is in the tracker only."
												: `${thread.unread} more comments are in the tracker only.`}
										</small>
									)}
								</>
							)}
						</Section>
					))}
				</>
			)}
		</>
	);
}
