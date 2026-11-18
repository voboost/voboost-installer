import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../store';
import { SelectControl } from '../SelectControl/SelectControl';

export function LanguageSelector({ className }: { className?: string }) {
    const { i18n } = useTranslation();
    const { language, setLanguage } = useAppStore();
    return (
        <SelectControl
            value={language}
            options={[
                { value: 'en', label: 'English' },
                { value: 'ru', label: 'Русский' },
            ]}
            className={className}
            onChange={(value) => {
                setLanguage(value as 'en' | 'ru');
                void i18n.changeLanguage(value);
            }}
        />
    );
}
