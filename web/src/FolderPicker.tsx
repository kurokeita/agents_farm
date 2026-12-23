import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Field } from "@base-ui/react/field";
import { useEffect, useState } from "react";
import { FormError } from "./FormError";
import { request } from "./store";

type Listing = { path: string; parent: string | null; folders: string[] };

export function PathField(props: {
	label: string;
	value: string;
	onChange: (path: string) => void;
}) {
	const [open, setOpen] = useState(false);
	return (
		<Field.Root className="field">
			<Field.Label>{props.label}</Field.Label>
			<div className="path-row">
				<Field.Control className="pixel-input" disabled value={props.value} />
				<Button
					type="button"
					className="pixel-button"
					onClick={() => setOpen(true)}
				>
					Browse
				</Button>
			</div>
			<Dialog.Root open={open} onOpenChange={setOpen}>
				<Dialog.Portal>
					<Dialog.Backdrop className="dialog-backdrop" />
					<Dialog.Popup className="dialog">
						<Dialog.Title>Choose clone folder</Dialog.Title>
						<FolderList
							start={props.value}
							onCancel={() => setOpen(false)}
							onChoose={(path) => {
								props.onChange(path);
								setOpen(false);
							}}
						/>
					</Dialog.Popup>
				</Dialog.Portal>
			</Dialog.Root>
		</Field.Root>
	);
}

function FolderList(props: {
	start: string;
	onCancel: () => void;
	onChoose: (path: string) => void;
}) {
	const [path, setPath] = useState(props.start);
	const [listing, setListing] = useState<Listing>();
	const [error, setError] = useState<string>();

	useEffect(() => {
		let current = true;
		request<Listing>(`/api/folders?path=${encodeURIComponent(path)}`).then(
			({ body, error }) => {
				if (!current) return;
				if (body) {
					setListing(body);
					// The home folder is listed after a saved folder that is gone, and that error stays.
					if (path !== "") setError(undefined);
				} else {
					setError(error);
					if (path === props.start) setPath("");
				}
			},
		);
		return () => {
			current = false;
		};
	}, [path, props.start]);

	return (
		<div className="folder-list">
			{listing && <p className="folder-path">{listing.path}</p>}
			<FormError error={error} />
			<ul>
				{listing?.parent != null && (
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
							onClick={() =>
								setPath(`${listing.path.replace(/\/$/, "")}/${name}`)
							}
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
				<Button
					type="button"
					className="pixel-button"
					disabled={!listing}
					onClick={() => listing && props.onChoose(listing.path)}
				>
					Choose this folder
				</Button>
			</div>
		</div>
	);
}
