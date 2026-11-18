import { ActionButton } from '../../components/ActionButton/ActionButton';
import { useWizard } from 'react-use-wizard';
import { useTranslation } from 'react-i18next';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Logo } from '../../components/Logo';
import { LogControls } from '../../components/LogControls';
import { LogText } from '../../components/LogViewer/LogText';
import { requestAppExit } from '../../services/platform';
import { useSharedStyles } from '../../styles/shared';
import { useAppStore } from '../../store';
import { injectBemClasses } from '../../utils/injectBemClasses';
import '../../components/MarkdownBlock';
import { getContent } from '../../content';
import './WelcomeScreen.css';

export function WelcomeScreen() {
    const sharedStyles = useSharedStyles();
    const { t } = useTranslation();
    const { language, addLogEntry, showGlobalLog, installLog } = useAppStore();
    const { nextStep } = useWizard();
    const content = getContent('welcome', language);

    return (
        <div className="welcome-screen__root">
            <div className="welcome-container">
                <div className="welcome-sidebar">
                    <Logo className="welcome-logo" />
                </div>

                <div className="welcome-content">
                    {showGlobalLog ? (
                        <LogText logs={installLog} />
                    ) : (
                        <div
                            dangerouslySetInnerHTML={{
                                __html: injectBemClasses(content, 'page-content'),
                            }}
                        />
                    )}
                </div>
            </div>

            <div className="welcome-footer">
                <div className="welcome-footer__sidebar">
                    <ActionButton size="large" onClick={() => requestAppExit()}>
                        {t('common.exit', 'Exit')}
                    </ActionButton>
                    <LogControls />
                </div>

                <div className="welcome-footer__content">
                    <LanguageSelector className="welcome-screen__dropdown" />

                    <ActionButton
                        appearance="primary"
                        size="large"
                        onClick={() => {
                            addLogEntry({ level: 'empty', message: '' });
                            nextStep();
                        }}
                        className={sharedStyles.primaryButton}
                    >
                        {t('welcome.button', 'Start Installation')}
                    </ActionButton>
                </div>
            </div>
        </div>
    );
}
