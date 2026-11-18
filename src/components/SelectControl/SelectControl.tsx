import React from 'react';
import {
    Menu,
    MenuTrigger,
    MenuPopover,
    MenuList,
    MenuItem,
    MenuButton,
    makeStyles,
    mergeClasses,
    tokens,
} from '@fluentui/react-components';

import { ChevronDownRegular } from '@fluentui/react-icons';

const useStyles = makeStyles({
    menuButton: {
        minWidth: '120px',
        // Arrow rotation
        '& .fui-MenuButton__menuIcon': {
            transition: 'transform 0.2s ease',
        },
    },
    menuButtonOpen: {
        '& .fui-MenuButton__menuIcon': {
            transform: 'rotate(180deg)',
        },
    },
    menuItem: {
        fontSize: '18px',
        fontWeight: tokens.fontWeightRegular,
    },
});

interface SelectControlProps {
    value: string;
    options: { value: string; label: string }[];
    onChange: (value: string) => void;
    disabled?: boolean;
    className?: string;
    label?: string;
}

export function SelectControl({
    value,
    options,
    onChange,
    disabled,
    className,
    label,
}: SelectControlProps) {
    const styles = useStyles();
    const [open, setOpen] = React.useState(false);
    return (
        <Menu open={open} onOpenChange={(_, data) => setOpen(data.open)}>
            <MenuTrigger disableButtonEnhancement>
                <MenuButton
                    className={mergeClasses(
                        styles.menuButton,
                        open && styles.menuButtonOpen,
                        className
                    )}
                    size="large"
                    disabled={disabled}
                    aria-label={label}
                    menuIcon={<ChevronDownRegular />}
                >
                    {options.find((option) => option.value === value)?.label}
                </MenuButton>
            </MenuTrigger>
            <MenuPopover>
                <MenuList>
                    {options.map((option) => (
                        <MenuItem
                            key={option.value}
                            className={styles.menuItem}
                            onClick={() => {
                                onChange(option.value);
                                setOpen(false);
                            }}
                        >
                            {option.label}
                        </MenuItem>
                    ))}
                </MenuList>
            </MenuPopover>
        </Menu>
    );
}
