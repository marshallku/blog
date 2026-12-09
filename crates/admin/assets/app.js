"use strict";

const DELETE_CONFIRM_MS = 3000;
const dateFormat = new Intl.DateTimeFormat("ko-KR", { dateStyle: "medium", timeStyle: "short" });

const state = {
    siteUrl: "",
    filter: "pending",
    comments: [],
};

const $ = (id) => document.getElementById(id);

class HttpError extends Error {
    constructor(status, message) {
        super(message);
        this.status = status;
    }
}

async function request(method, path, body) {
    const response = await fetch(path, {
        method,
        headers: body ? { "Content-Type": "application/json" } : undefined,
        body: body ? JSON.stringify(body) : undefined,
        credentials: "same-origin",
    });

    if (response.ok) {
        return response.status === 200 ? response.json() : null;
    }

    const payload = await response.json().catch(() => ({}));
    throw new HttpError(response.status, payload.message ?? `요청 실패 (${response.status})`);
}

function showLogin() {
    $("login").hidden = false;
    $("board").hidden = true;
    $("account").hidden = true;
}

function showBoard(account) {
    state.siteUrl = account.siteUrl;
    $("account-name").textContent = account.name;
    $("login").hidden = true;
    $("board").hidden = false;
    $("account").hidden = false;
}

function handleError(error, target) {
    if (error instanceof HttpError && error.status === 401) {
        showLogin();
        return;
    }
    console.error(error);
    $(target).textContent = error.message;
}

function isReply(comment) {
    return Boolean(comment.parentCommentId);
}

/** Groups the flat newest-first list into threads ordered by latest activity. */
function buildThreads(comments) {
    const byId = new Map();
    const threads = [];

    for (const comment of comments) {
        if (!isReply(comment)) {
            const thread = { root: comment, replies: [], orphan: false };
            byId.set(comment._id, thread);
            threads.push(thread);
        }
    }

    for (const comment of comments) {
        if (!isReply(comment)) {
            continue;
        }
        const thread = byId.get(comment.parentCommentId);
        if (thread) {
            thread.replies.push(comment);
            continue;
        }
        threads.push({ root: comment, replies: [], orphan: true });
    }

    for (const thread of threads) {
        thread.replies.sort((a, b) => a.createdAt.localeCompare(b.createdAt));
        thread.last = thread.replies.at(-1) ?? thread.root;
    }

    return threads.sort((a, b) => b.last.createdAt.localeCompare(a.last.createdAt));
}

function needsReply(thread) {
    return !thread.last.byPostAuthor;
}

function element(tag, className, text) {
    const node = document.createElement(tag);
    if (className) {
        node.className = className;
    }
    if (text !== undefined) {
        node.textContent = text;
    }
    return node;
}

function postUrl(slug) {
    return `${state.siteUrl}${slug.startsWith("/") ? "" : "/"}${slug}`;
}

function renderComment(comment, reply) {
    const classes = ["comment"];
    if (reply) {
        classes.push("comment--reply");
    }
    if (comment.byPostAuthor) {
        classes.push("comment--author");
    }

    const node = element("article", classes.join(" "));
    const meta = element("div", "comment__meta");
    meta.append(element("span", "comment__name", comment.name));
    if (comment.email) {
        meta.append(element("span", "", comment.email));
    }
    if (comment.url) {
        const link = element("a", "", comment.url);
        link.href = comment.url;
        link.rel = "noopener noreferrer nofollow";
        link.target = "_blank";
        meta.append(link);
    }
    meta.append(element("time", "", dateFormat.format(new Date(comment.createdAt))));

    const remove = element("button", "danger", "삭제");
    remove.type = "button";
    remove.addEventListener("click", () => deleteComment(comment, remove));
    meta.append(remove);

    node.append(meta, element("p", "comment__body", comment.body));
    return node;
}

function renderReplyForm(thread) {
    const form = element("form", "reply");
    const textarea = element("textarea");
    textarea.name = "body";
    textarea.required = true;
    textarea.placeholder = "답글 작성 (⌘/Ctrl + Enter로 등록)";

    const actions = element("div", "reply__actions");
    const error = element("span", "error");
    const submit = element("button", "", "답글 등록");
    submit.type = "submit";
    actions.append(error, submit);
    form.append(textarea, actions);

    textarea.addEventListener("keydown", (event) => {
        if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
            event.preventDefault();
            form.requestSubmit();
        }
    });

    form.addEventListener("submit", async (event) => {
        event.preventDefault();
        submit.disabled = true;
        error.textContent = "";
        try {
            await request("POST", `/api/comments/${thread.root._id}/reply`, {
                postSlug: thread.root.postSlug,
                body: textarea.value,
            });
            await loadComments();
        } catch (failure) {
            submit.disabled = false;
            if (failure instanceof HttpError && failure.status === 401) {
                showLogin();
                return;
            }
            console.error(failure);
            error.textContent = failure.message;
        }
    });

    return form;
}

function renderThread(thread) {
    const node = element("li", "thread");
    const post = element("a", "thread__post", thread.root.postSlug);
    post.href = postUrl(thread.root.postSlug);
    post.target = "_blank";
    post.rel = "noopener";
    node.append(post);

    if (thread.orphan) {
        node.append(element("p", "thread__orphan", "원댓글이 불러온 범위 밖에 있습니다."));
    }

    node.append(renderComment(thread.root, thread.orphan));
    for (const reply of thread.replies) {
        node.append(renderComment(reply, true));
    }
    if (!thread.orphan) {
        node.append(renderReplyForm(thread));
    }
    return node;
}

function render() {
    const threads = buildThreads(state.comments).filter((thread) => state.filter === "all" || needsReply(thread));
    $("threads").replaceChildren(...threads.map(renderThread));
    $("empty").hidden = threads.length > 0;
}

async function loadComments() {
    $("board-error").textContent = "";
    try {
        state.comments = await request("GET", `/api/comments?limit=${$("limit").value}`);
        render();
    } catch (error) {
        handleError(error, "board-error");
    }
}

async function deleteComment(comment, button) {
    if (button.dataset.armed !== "true") {
        button.dataset.armed = "true";
        button.textContent = "정말 삭제?";
        setTimeout(() => {
            button.dataset.armed = "false";
            button.textContent = "삭제";
        }, DELETE_CONFIRM_MS);
        return;
    }

    button.disabled = true;
    try {
        await request("DELETE", `/api/comments/${comment._id}`);
        await loadComments();
    } catch (error) {
        button.disabled = false;
        handleError(error, "board-error");
    }
}

async function signIn(event) {
    event.preventDefault();
    const form = event.currentTarget;
    const data = new FormData(form);
    $("login-error").textContent = "";
    try {
        const account = await request("POST", "/api/session", {
            name: data.get("name"),
            password: data.get("password"),
        });
        form.reset();
        showBoard(account);
        await loadComments();
    } catch (error) {
        console.error(error);
        $("login-error").textContent = error.message;
    }
}

async function signOut() {
    try {
        await request("DELETE", "/api/session");
    } catch (error) {
        console.error(error);
    }
    state.comments = [];
    showLogin();
}

function selectFilter(button) {
    state.filter = button.dataset.filter;
    for (const tab of document.querySelectorAll("[data-filter]")) {
        tab.setAttribute("aria-selected", String(tab === button));
    }
    render();
}

async function init() {
    $("login").addEventListener("submit", signIn);
    $("sign-out").addEventListener("click", signOut);
    $("refresh").addEventListener("click", loadComments);
    $("limit").addEventListener("change", loadComments);
    for (const tab of document.querySelectorAll("[data-filter]")) {
        tab.addEventListener("click", () => selectFilter(tab));
    }

    try {
        showBoard(await request("GET", "/api/session"));
        await loadComments();
    } catch (error) {
        if (!(error instanceof HttpError && error.status === 401)) {
            console.error(error);
            $("login-error").textContent = error.message;
        }
        showLogin();
    }
}

init();
