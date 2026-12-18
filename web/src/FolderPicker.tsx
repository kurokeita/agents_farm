import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Field } from "@base-ui/react/field";
import { useEffect, useState } from "react";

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
		fetch(`/api/folders?path=${encodeURIComponent(path)}`)
			.then(async (res) => ({ ok: res.ok, body: await res.json() }))
			.then(({ ok, body }) => {
				if (!current) return;
				setError(ok ? undefined : body.error);
				if (ok) setListing(body);
			})
			.catch(() => current && setError("Could not reach the factory."));
		return () => {
			current = false;
		};
	}, [path]);

	return (
		<div className="folder-list">
			{listing && <p className="folder-path">{listing.path}</p>}
			{error && (
				<p className="form-error" role="alert">
					{error}
				</p>
			)}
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
