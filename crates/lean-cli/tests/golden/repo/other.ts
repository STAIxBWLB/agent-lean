export function remote(): void {}

export const shared = (): void => {
  remote();
};

export interface Other {
  shared(): void;
}
