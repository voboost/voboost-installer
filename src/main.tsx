import ReactDOM from 'react-dom/client';
import './components/Reset/Reset.css';
import './components/Scrollbar/Scrollbar.css';

async function bootstrap() {
    const parameters = new URLSearchParams(window.location.search);
    if (parameters.get('view') === 'licenses') {
        const { LicensesScreen } = await import('./screens/LicensesScreen');
        ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
            <LicensesScreen name={parameters.get('document') ?? ''} />
        );
        return;
    }
    const { initLanguage } = await import('./i18n');
    const lang = await initLanguage();
    const [{ default: App }, { useAppStore }] = await Promise.all([
        import('./App'),
        import('./store'),
    ]);
    useAppStore.getState().setLanguage(lang as 'en' | 'ru');
    ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(<App />);
}

bootstrap();
