import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Field } from "@base-ui/react/field";
import { Input } from "@base-ui/react/input";
import { useEffect, useState } from "react";
import { FormError } from "./FormError";
import { request } from "./store";

type Listing = {
	path: string;
	parent: string | null;
	folders: string[];
	files: string[];
};

export function PathField(props: {
	label: string;
	value: string;
	onChange: (path: string) => void;
}) {
	return (
		<Field.Root className="field">
			<Field.Label>{props.label}</Field.Label>
			<div className="path-row">
				<PathPicker {...props} title="Choose clone folder" />
			</div>
		</Field.Root>
	);
}

/** With a `root` it picks a file in that folder, or a `folder`, as a path relative to it. */
export function PathPicker(props: {
	label: string;
	title: string;
	value: string;
	root?: string;
	folder?: boolean;
	onChange: (path: string) => void;
}) {
	const { root } = props;
	const [open, setOpen] = useState(false);
	return (
		<>
			<Input
				className="pixel-input"
				aria-label={props.label}
				disabled
				placeholder={root === "" ? "Choose the clone path first" : undefined}
				value={props.value}
			/>
			<Button
				type="button"
				className="pixel-button"
				aria-label={`Browse: ${props.label}`}
				disabled={root === ""}
				onClick={() => setOpen(true)}
			>
				Browse
			</Button>
			<Dialog.Root open={open} onOpenChange={setOpen}>
				<Dialog.Portal>
					<Dialog.Backdrop className="dialog-backdrop" />
					<Dialog.Popup className="dialog">
						<Dialog.Title>{props.title}</Dialog.Title>
						<FolderList
							start={root ?? props.value}
							root={root}
							folder={props.folder}
							onCancel={() => setOpen(false)}
							onChoose={(path) => {
								props.onChange(path);
								setOpen(false);
							}}
						/>
					</Dialog.Popup>
				</Dialog.Portal>
			</Dialog.Root>
		</>
	);
}

function FolderList(props: {
	start: string;
	root?: string;
	folder?: boolean;
	onCancel: () => void;
	onChoose: (path: string) => void;
}) {
	const { start, root } = props;
	const picksFile = root !== undefined && !props.folder;
	const [path, setPath] = useState(start);
	const [listing, setListing] = useState<Listing>();
	const [error, setError] = useState<string>();

	useEffect(() => {
		let current = true;
		const files = picksFile ? "&files=true" : "";
		request<Listing>(
			`/api/folders?path=${encodeURIComponent(path)}${files}`,
		).then(({ body, error }) => {
			if (!current) return;
			if (body) {
				setListing(body);
				// The home folder is listed after a saved folder that is gone, and that error stays.
				if (path !== "") setError(undefined);
			} else {
				setError(error);
				if (path === start && root === undefined) setPath("");
			}
		});
		return () => {
			current = false;
		};
	}, [path, start, root, picksFile]);

	const within = (name: string) =>
		`${listing?.path.replace(/\/$/, "")}/${name}`;
	const choose = (path: string) =>
		props.onChoose(
			root === undefined ? path : path.slice(root.length + 1) || ".",
		);

	return (
		<div className="folder-list">
			{listing && <p className="folder-path">{listing.path}</p>}
			<FormError error={error} />
			<ul>
				{listing?.parent != null && listing.path !== root && (
					<li>
						<Button
							type="button"
							className="pixel-option"
							aria-label="Up one folder"
							onClick={() => setPath(listing.parent as string)}
						>
							..
						</Button>
					</li>
				)}
				{listing?.folders.map((name) => (
					<li key={name}>
						<Button
							type="button"
							className="pixel-option"
							onClick={() => setPath(within(name))}
						>
							{picksFile ? `${name}/` : name}
						</Button>
					</li>
				))}
				{picksFile &&
					listing?.files.map((name) => (
						<li key={name}>
							<Button
								type="button"
								className="pixel-option"
								onClick={() => choose(within(name))}
							>
								{name}
							</Button>
						</li>
					))}
			</ul>
			<div className="form-actions">
				<Button type="button" className="pixel-button" onClick={props.onCancel}>
					Cancel
				</Button>
				{!picksFile && (
					<Button
						type="button"
						className="pixel-button"
						disabled={!listing}
						onClick={() => listing && choose(listing.path)}
					>
						Choose this folder
					</Button>
				)}
			</div>
		</div>
	);
}
