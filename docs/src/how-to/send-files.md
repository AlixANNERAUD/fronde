# Send images and files

You can send images and files with a message in the chat, in a new conversation or in an existing
one. Your agent reads them.

## Add files

When you first open the chat, wait for the paperclip to become available. If you paste or drop
a file before then, the page does not keep it. Add it again once the node responds.

Use one of these three ways:

- **Paste** into the message box: a screenshot, a copied image or copied files. If the clipboard
  also holds text, Fronde adds the files only when each non-empty line ends with the name of a
  copied file. Other text pastes as usual.
- **Drag** files from your computer and drop them on the message box.
- Press the **paperclip** button and choose files.

Each file shows above the message box while it uploads. Press its cross to stop the upload or
delete the uploaded file. The send button waits until every upload ends. If an upload fails,
check the message next to the file in your interface language. Remove the failed file before
sending. To retry, add it again. Fronde does not retry automatically.
You can send files without text.

One message carries at most 10 files. One file has at most 20 MiB, unless
[`[web] attachment_size`](../reference/configuration.md#web) sets another limit.
If you reach the limit for unsent uploads, send or remove files you already added before you add
more. Unsent uploads expire after 24 hours. The files of a draft that a page reload lost still
count until they expire.

## What the agent gets

Fronde decides the type of a file from its bytes, not from its name. PNG, JPEG, GIF and WebP are
images. Every other file, SVG included, is a file.

The preview you see during upload comes from your browser. If the node reports an unknown binary
type, the draft shows **Attached as a file, not an inline image**. A preview alone does not mean
the agent gets the image in the message.

- An image goes in the message itself when the agent says it accepts images. The image must have
  at most 3.75 MB, and the images of one message at most 15 MB together.
- Every other file, and every other image, goes by its path. Fronde puts it in a directory that
  the thread's agent can read and cannot change, and names the path, the type and the size in the
  prompt.

A sub-agent does not get the files of its parent. Its sandbox does not let it read them.

## Where the files go

Your message shows images as pictures and other files as downloads. Fronde keeps the files in the
[data directory](../reference/data-directory.md):

- A file that no message sends is deleted after 24 hours.
- A sent file stays as long as its conversation. Archiving a conversation keeps its files.

Fronde does not delete a conversation, so it keeps sent files until you remove the data.

## Through a central, a paired machine or a proxy

Files work the same through a [central](set-up-a-central.md) and on a
[paired machine](pair-two-machines.md): only you, signed in there, can send or read them. A
reverse proxy may limit the size of a request: see [Run behind a reverse proxy](reverse-proxy.md).

In the desktop application, a click on an image opens it in your browser, which asks you to sign
in. Downloading a file from the application window has not been tried.
