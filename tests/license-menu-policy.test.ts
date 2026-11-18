import fs from 'node:fs';
import { expect, it } from 'vitest';

const source = fs.readFileSync(new URL('../src-tauri/src/licenses.rs', import.meta.url), 'utf8');

it('constructs only the license action on Windows without the default native Quit path', () => {
    const windows =
        /#\[cfg\(target_os = "windows"\)\]\s*fn platform_menu\([^]*?(?=\n#\[cfg\(not\(target_os = "windows"\)\)\])/u.exec(
            source
        )?.[0];
    expect(windows, 'Windows must own a separate explicit menu constructor').toBeDefined();
    expect(windows).not.toMatch(/Menu::default|PredefinedMenuItem|\bquit\b|\bexit\b/u);
    expect(windows!.replace(/\s+/gu, '')).toContain(
        'Menu::with_items(app,&[&Submenu::with_items(app,"Help",true,&[item])?])'
    );
    const installer = /pub\(crate\) fn install_menu\([^]*?(?=\nfn is_license_menu)/u.exec(
        source
    )?.[0];
    expect(installer).toContain('platform_menu(app, &item)?');
    expect(installer).toContain('Submenu::new(app, "Licenses", true)?');
    expect(installer).toContain('for name in get_license_catalog()');
    expect(installer!.replace(/\s+/gu, '')).toContain(
        'MenuItem::with_id(app,name,notice_title(name)'
    );
    expect(installer).not.toMatch(/Menu::default|PredefinedMenuItem/u);
    const mac = source.slice(
        source.indexOf('#[cfg(not(target_os = "windows"))]\nfn platform_menu')
    );
    expect(mac).toContain('Menu::default(app)?');
});

it('keeps the document viewer fixed to English allowlisted notices without localization or a selector', () => {
    expect(source).toContain('.filter(|name| *name != "LICENSE.ru.md")');
    expect(source).toContain('*entry == name && *entry != "LICENSE.ru.md"');
    expect(source).toContain('open_window(app, id, activate)?');
    expect(source).not.toMatch(/license-language|set_license_menu_language|AtomicBool/u);
});
