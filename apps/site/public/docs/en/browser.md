# Browser

Open web pages in the app, show agents what to change, or let them check the page themselves.

## Open a browser tab

Select **+** in the tab bar, choose **Browser**, and enter an address. You can also enter the path of an HTML file in the project. Sign-ins are kept.

Open the more (⋯) menu and choose a mobile, tablet, 4:3, 16:10, or 16:9 size under **Viewport**.

## Click to request changes

1. Select the target icon to the right of the address bar.
2. Click the element you want to change.
3. Choose a session, describe the change, and press [[Enter]].

The element's selector, tag, text, and page address are sent with your message. Screenshots and computed styles are not.

## Let an agent use the browser

```
Open localhost:3000 and check that sign-up works.
```

The agent opens tabs, reads pages, clicks, and types. It does not take over your mouse or keyboard. A bar below the address bar shows what the agent is doing. Select **Stop agent control** to stop it right away.

> warn: Agents can use the sites you are signed in to. Take care on pages where actions are hard to undo, such as payments and account settings.

## HTML viewer

You can open HTML reports and mockups made by an agent the same way, and click elements to request changes. In VS Code, open an HTML file and select the viewer button at the top right of the editor.
