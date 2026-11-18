export function licenseText(name: string, content: string): string {
    if (!name.endsWith('.html')) return content;
    const document = new DOMParser().parseFromString(content, 'text/html');
    document.querySelectorAll('head, script, style').forEach((element) => element.remove());
    document.querySelectorAll('br').forEach((element) => element.replaceWith('\n'));
    document.querySelectorAll('h1, h2, h3, h4, h5, h6, p, div, li, pre, tr').forEach((element) => {
        element.prepend('\n');
        element.append('\n');
    });
    return document.body.textContent ?? '';
}
